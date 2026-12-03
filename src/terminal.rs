//! The one owner of raw mode and the alternate screen, which it also hands
//! to `$EDITOR` and takes back.

use std::fs::{self, OpenOptions};
use std::future::Future;
use std::io::{self, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::panic;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::task::Poll;

use anyhow::{Context, bail};
use crossterm::event::{DisableBracketedPaste, EnableBracketedPaste};
use crossterm::terminal::{self, EnterAlternateScreen, LeaveAlternateScreen};
use crossterm::{cursor, execute};
use tokio::signal::unix::{SignalKind, signal};

static ACTIVE: AtomicBool = AtomicBool::new(false);
/// How many times the terminal has been handed to another program and
/// taken back, so a shutdown future can tell a handoff ended.
static HANDOFFS: AtomicU64 = AtomicU64::new(0);
static PANIC_HOOK: Once = Once::new();

/// Holds the terminal in raw mode on the alternate screen. Dropping it, or a
/// panic anywhere while it lives, puts the terminal back.
#[derive(Debug)]
pub struct Guard(());

impl Guard {
    pub fn enter() -> io::Result<Self> {
        PANIC_HOOK.call_once(restore_before_panic_message);
        // From here on, an early return drops the guard and restores.
        let guard = Self(());
        take_over()?;
        Ok(guard)
    }
}

/// Raw mode, the alternate screen, a hidden cursor and bracketed paste, so
/// pasted text arrives whole instead of as keys.
fn take_over() -> io::Result<()> {
    terminal::enable_raw_mode()?;
    ACTIVE.store(true, Ordering::SeqCst);
    execute!(
        io::stdout(),
        EnterAlternateScreen,
        cursor::Hide,
        EnableBracketedPaste
    )
}

impl Drop for Guard {
    fn drop(&mut self) {
        restore();
    }
}

/// Leaves raw mode and the alternate screen. Safe to call more than once:
/// only the first call after [`take_over`] writes anything.
fn restore() {
    if !ACTIVE.swap(false, Ordering::SeqCst) {
        return;
    }
    if let Err(error) = terminal::disable_raw_mode() {
        tracing::warn!(%error, "could not leave raw mode");
    }
    if let Err(error) = execute!(
        io::stdout(),
        DisableBracketedPaste,
        LeaveAlternateScreen,
        cursor::Show
    ) {
        tracing::warn!(%error, "could not leave the alternate screen");
    }
}

/// Opens the user's editor on `text` and returns the file as they saved it.
/// The editor is `$EDITOR`, else `$VISUAL`, else `vi`, run by `sh` so a
/// value with arguments works. The file is new, mode 0600, in `dir`, and
/// removed afterwards however the editor ends. While the editor runs, the
/// terminal is out of raw mode and on the main screen; it is taken back on
/// every way out, panics included, and the caller must draw the whole screen
/// again. An editor that exits non-zero is an error.
pub fn edit(text: &str, dir: &Path) -> anyhow::Result<String> {
    edit_with(&editor(), text, dir)
}

/// [`edit`] with the editor command `editor`.
fn edit_with(editor: &str, text: &str, dir: &Path) -> anyhow::Result<String> {
    let file = TempFile::create(dir, text)?;
    edit_file_with(editor, &file.0)?;
    fs::read_to_string(&file.0).with_context(|| format!("could not read {}", file.0.display()))
}

/// Opens the user's editor, as [`edit`] does, on the file at `path` itself.
pub fn edit_file(path: &Path) -> anyhow::Result<()> {
    edit_file_with(&editor(), path)
}

/// [`edit_file`] with the editor command `editor`.
fn edit_file_with(editor: &str, path: &Path) -> anyhow::Result<()> {
    let status = {
        let _handed_over = HandedOver::begin();
        Command::new("sh")
            .arg("-c")
            .arg(format!("{editor} \"$1\""))
            .arg("sh")
            .arg(path)
            .status()
    }
    .with_context(|| format!("could not start `{editor}`"))?;
    if !status.success() {
        bail!("`{editor}` exited with {status}");
    }
    Ok(())
}

/// The editor the environment names.
fn editor() -> String {
    editor_command(std::env::var("EDITOR").ok(), std::env::var("VISUAL").ok())
}

/// The editor to run: the first of `editor` and `visual` that is set and
/// not blank, else `vi`.
fn editor_command(editor: Option<String>, visual: Option<String>) -> String {
    [editor, visual]
        .into_iter()
        .flatten()
        .map(|value| value.trim().to_owned())
        .find(|value| !value.is_empty())
        .unwrap_or_else(|| "vi".to_owned())
}

/// A new file only the user can read, removed on drop.
struct TempFile(PathBuf);

impl TempFile {
    /// Creates the file holding `text` in `dir`, which is created if
    /// missing. A name already taken, perhaps by another user in a shared
    /// folder, is skipped rather than written through.
    fn create(dir: &Path, text: &str) -> anyhow::Result<Self> {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        fs::create_dir_all(dir).with_context(|| format!("could not create {}", dir.display()))?;
        let mut attempts = 0;
        loop {
            let n = NEXT.fetch_add(1, Ordering::SeqCst);
            let path = dir.join(format!("ratatoist-edit-{}-{n}.md", std::process::id()));
            let mut file = match OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&path)
            {
                Ok(file) => file,
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists && attempts < 100 => {
                    attempts += 1;
                    continue;
                }
                Err(error) => {
                    return Err(error)
                        .with_context(|| format!("could not create {}", path.display()));
                }
            };
            // From here on, an early return drops the file and removes it.
            let created = Self(path);
            file.write_all(text.as_bytes())
                .and_then(|()| file.sync_all())
                .with_context(|| format!("could not write {}", created.0.display()))?;
            return Ok(created);
        }
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.0)
            && error.kind() != io::ErrorKind::NotFound
        {
            tracing::warn!(%error, path = %self.0.display(), "could not remove the editor's file");
        }
    }
}

/// The terminal handed to another program: out of raw mode and on the main
/// screen. Dropping it takes the terminal back, if the guard held it before.
struct HandedOver {
    held: bool,
}

impl HandedOver {
    fn begin() -> Self {
        let held = ACTIVE.load(Ordering::SeqCst);
        restore();
        Self { held }
    }
}

impl Drop for HandedOver {
    fn drop(&mut self) {
        HANDOFFS.fetch_add(1, Ordering::SeqCst);
        if self.held
            && let Err(error) = take_over()
        {
            tracing::warn!(%error, "could not take the terminal back");
        }
    }
}

/// Restores the terminal before the panic message prints, so the message
/// lands on the main screen where it stays readable.
fn restore_before_panic_message() {
    let print_panic = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        restore();
        tracing::error!("{info}");
        print_panic(info);
    }));
}

/// Resolves on SIGINT, SIGTERM or SIGHUP, so the runtime can return and the
/// guard can restore the terminal instead of the process dying in raw mode.
/// Raw mode turns Ctrl-C into a key press, so SIGINT only comes from outside,
/// as with `kill -INT`, or while the terminal is handed to an editor, when
/// Ctrl-C in one that leaves the terminal alone (`code --wait`) reaches
/// ratatoist's process group too. A SIGINT from a handoff is dropped: the
/// first poll after one listens for SIGINT afresh, forgetting any that
/// came before. SIGTERM and SIGHUP always resolve it.
pub fn shutdown_signal() -> io::Result<impl Future<Output = ()>> {
    let mut interrupt = signal(SignalKind::interrupt())?;
    let mut terminate = signal(SignalKind::terminate())?;
    let mut hangup = signal(SignalKind::hangup())?;
    let mut handoffs = HANDOFFS.load(Ordering::SeqCst);
    Ok(std::future::poll_fn(move |cx| {
        let now = HANDOFFS.load(Ordering::SeqCst);
        if now != handoffs {
            handoffs = now;
            match signal(SignalKind::interrupt()) {
                Ok(fresh) => interrupt = fresh,
                Err(error) => tracing::warn!(%error, "could not listen for SIGINT afresh"),
            }
        }
        let received = [&mut interrupt, &mut terminate, &mut hangup]
            .into_iter()
            .any(|signal| signal.poll_recv(cx).is_ready());
        if received {
            Poll::Ready(())
        } else {
            Poll::Pending
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh folder for one test, removed when dropped.
    struct Dir(PathBuf);

    impl Dir {
        fn new(test: &str) -> Self {
            let path =
                std::env::temp_dir().join(format!("ratatoist-edit-{test}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            Self(path)
        }

        fn files(&self) -> Vec<PathBuf> {
            fs::read_dir(&self.0)
                .unwrap()
                .map(|entry| entry.unwrap().path())
                .collect()
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn the_editor_is_editor_then_visual_then_vi() {
        let some = |value: &str| Some(value.to_owned());

        assert_eq!(editor_command(some("hx"), some("code --wait")), "hx");
        assert_eq!(editor_command(some("  "), some("nano")), "nano");
        assert_eq!(editor_command(None, some(" code --wait ")), "code --wait");
        assert_eq!(editor_command(None, None), "vi");
    }

    #[test]
    fn the_editor_gets_the_text_and_what_it_saves_comes_back() {
        let dir = Dir::new("roundtrip");
        let editor = r#"f() { tr a-z A-Z < "$1" > "$1.up" && mv "$1.up" "$1"; }; f"#;

        let saved = edit_with(editor, "line one\nline two\n", &dir.0).unwrap();

        assert_eq!(saved, "LINE ONE\nLINE TWO\n");
        assert_eq!(dir.files(), Vec::<PathBuf>::new());
    }

    #[test]
    fn the_file_is_only_readable_by_the_user_and_gone_afterwards() {
        let dir = Dir::new("mode");
        let editor = r#"f() { ls -l "$1" | cut -c1-10 > "$1.mode" && mv "$1.mode" "$1"; }; f"#;

        let saved = edit_with(editor, "", &dir.0).unwrap();

        assert_eq!(saved.trim(), "-rw-------");
        assert_eq!(dir.files(), Vec::<PathBuf>::new());
    }

    #[test]
    fn an_editor_that_fails_is_an_error_and_its_file_is_gone() {
        let dir = Dir::new("fails");

        let error = edit_with("false", "draft", &dir.0).unwrap_err();

        assert!(
            format!("{error:#}").contains("`false` exited with"),
            "{error:#}"
        );
        assert_eq!(dir.files(), Vec::<PathBuf>::new());
    }

    #[test]
    fn a_missing_folder_is_created() {
        let dir = Dir::new("missing");
        let inner = dir.0.join("cache");

        let saved = edit_with("true", "kept", &inner).unwrap();

        assert_eq!(saved, "kept");
        assert!(inner.is_dir());
    }

    #[test]
    fn a_file_is_edited_in_place() {
        let dir = Dir::new("inplace");
        let path = dir.0.join("config.toml");
        fs::write(&path, "# header\n").unwrap();

        edit_file_with(r#"f() { echo "[ui]" >> "$1"; }; f"#, &path).unwrap();

        assert_eq!(fs::read_to_string(&path).unwrap(), "# header\n[ui]\n");
    }
}
