<div align="center"><pre>
░█▀▄░█▀█░▀█▀░█▀█░▀█▀░█▀█░▀█▀░█▀▀░▀█▀
░█▀▄░█▀█░░█░░█▀█░░█░░█░█░░█░░▀▀█░░█░
░▀░▀░▀░▀░░▀░░▀░▀░░▀░░▀▀▀░▀▀▀░▀▀▀░░▀░
</pre></div>

A keyboard-first terminal client for [Todoist](https://todoist.com). It runs on Linux and macOS, in a terminal of at least 40 columns by 10 rows.

[![crates.io](https://img.shields.io/crates/v/ratatoist.svg)](https://crates.io/crates/ratatoist)

![ratatoist --demo: Today with the detail beside the list, the priority picker, the palette, Projects, Labels and the key cheatsheet](https://raw.githubusercontent.com/cxrlos/ratatoist/main/docs/demo.gif)

## Install

Pick one. Each puts `ratatoist` on your `PATH`.

```bash
# From source, with Rust 1.88 or newer
cargo install --locked ratatoist

# A prebuilt binary, through cargo-binstall
cargo binstall ratatoist

# Homebrew
brew install cxrlos/tap/ratatoist

# Nix, run once or install into your profile (builds main, not a release)
nix run github:cxrlos/ratatoist
nix profile install github:cxrlos/ratatoist

# The shell installer from the latest GitHub release
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/cxrlos/ratatoist/releases/latest/download/ratatoist-installer.sh \
  | sh
```

Prebuilt binaries cover `x86_64` and `aarch64` on Linux and macOS. Every [GitHub release](https://github.com/cxrlos/ratatoist/releases) carries the archives and their checksums.

### Shell completions and the man page

`ratatoist completions <bash|zsh|fish>` prints the completion script for a shell. Write it where your shell looks:

```bash
# bash, with bash-completion
ratatoist completions bash > ~/.local/share/bash-completion/completions/ratatoist

# zsh: any folder on your fpath, added before compinit runs
ratatoist completions zsh > ~/.zfunc/_ratatoist

# fish
ratatoist completions fish > ~/.config/fish/completions/ratatoist.fish
```

Each release archive also carries the scripts under `completions/` and the man pages under `man/`. To read `man ratatoist`, copy the pages from the unpacked archive into a folder on your `MANPATH`:

```bash
mkdir -p ~/.local/share/man/man1
cp ratatoist-<target>/man/*.1 ~/.local/share/man/man1/
```

Homebrew does not link either into its completion or man folders: the formula keeps both under `$(brew --prefix)/share/ratatoist/`, so `man "$(brew --prefix)/share/ratatoist/man/ratatoist.1"` reads the page there.

## Quick start

Try it first on a made-up account. This needs no Todoist account and makes no network requests:

```bash
ratatoist --demo
```

Then log in once with your [Todoist API token](https://app.todoist.com/app/settings/integrations/developer). ratatoist checks it with Todoist and keeps it in your OS keyring:

```bash
ratatoist auth login
ratatoist
```

Press `?` anywhere to see the keys for the screen you are on.

## Docs

- [Configuration](https://github.com/cxrlos/ratatoist/blob/main/docs/config.md): `config.toml`, keys and themes.
- [Keymap](https://github.com/cxrlos/ratatoist/blob/main/docs/keymap.md): every action with its default keys, generated from the code.
- [Logging in](https://github.com/cxrlos/ratatoist/blob/main/docs/auth.md): the API token and the OS keyring.

## Contributing and security

Contributions are welcome; [CONTRIBUTING.md](https://github.com/cxrlos/ratatoist/blob/main/CONTRIBUTING.md) explains the workflow. Please report vulnerabilities privately as described in [SECURITY.md](https://github.com/cxrlos/ratatoist/blob/main/SECURITY.md), not in a public issue.

## License

Licensed under either of [Apache License, Version 2.0](https://github.com/cxrlos/ratatoist/blob/main/LICENSE-APACHE) or [MIT license](https://github.com/cxrlos/ratatoist/blob/main/LICENSE-MIT), at your option.

ratatoist is not created by, affiliated with or supported by Doist.
