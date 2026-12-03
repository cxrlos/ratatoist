# Edit config.toml in $EDITOR and reload it live

The settings overlay (`,`) shows every `config.toml` key with the value in force and where it came from, and `e` there opens `config.toml` in my editor (`$EDITOR`, then `$VISUAL`, then `vi`). When the file is missing, ratatoist first creates it, mode 0600, holding a header of comments only: a pointer to `docs/config.md` and every section with an example value, commented out, so creating it changes no setting. When the editor exits, ratatoist reads the file again and applies at once what it can: the theme, the icon set, the keys, the wide-layout columns, Upcoming's days and the idle timeout. `[updates] check` is read only at startup, so a change to it says in the notice that it takes effect at the next start. A section that now has a problem keeps what was in force before the edit, and the problem shows under its section in the overlay; a file I left unchanged, or an editor that failed or exited non-zero, changes nothing. I want to change a setting without leaving ratatoist or remembering where the file lives, and the editor is where I already write TOML: a form inside the TUI would have to know every key's type and keep my comments, which the file already does.

## Considered options

- **Editing values inside the overlay**: rejected. Every editable key would become one ratatoist writes into a file I edit by hand, which ADR 0004 keeps to `[theme] name`.
- **Restart to apply**: rejected. Losing the screen I was on to see a new theme or key is the friction the overlay exists to remove.
- **Reloading on a file watch**: rejected. ratatoist knows when the editor it started exits; watching the folder adds a dependency and races with editors that write through a temporary file.
- **Opening the editor on a missing file without creating it**: rejected. An editor that refuses to save into a missing folder, or saves an empty file, gives no hint of what the file takes; the commented header does.
- **Resetting a broken section to its defaults, as at startup**: rejected. A typo mid-edit would drop my keys or theme for the session; keeping what was in force is the smaller surprise.

## Consequences

`config.toml` now has a second way to change from inside ratatoist, through my editor, besides the picked theme of ADR 0004; ratatoist itself still writes no other key. The header is the only content ratatoist writes into a new file, and only when there is none. `--demo` has no config folder and opens no editor: the overlay shows the defaults and says why. The Not logged in screen has a config folder, so it can edit the file. While the editor runs, the loop waits: no sync answer, live message or tick is handled until it exits. A bad binding in one `[keys.CONTEXT]` table keeps the whole keymap from before the edit, not just that table. A new setting needs a row in the overlay's table, and if it applies live, a line in the reload.
