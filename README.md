# ballesterm

A native macOS terminal emulator written in Rust. It focuses on speed, with vertical tabs, command blocks, a Markdown wiki with runnable commands, and side panels for coding agents and listening ports.

> [!WARNING]
> **Personal project.** ballesterm is built for my own use and has only been tested on my own machine (Apple Silicon, recent macOS). It is **macOS-only**: it does not build or run on Linux or Windows. There are no releases, no support, and no stability guarantees. Use it at your own risk.

## Features

- **Command blocks:** each command and its output are grouped together, with the exit status and duration.
- **Vertical tabs and split panes:** a pane can hold either a terminal or a wiki note.
- **Native input editor** with syntax highlighting and suggestions drawn from local history, paths, git, package scripts, `$PATH` and command specs.
- **Markdown wiki:** global and per-project notes whose code blocks you can run, including `{{param}}` placeholders and "Run all".
- **Agents panel:** live status and usage quota for Claude Code, Codex, OpenCode, Grok Build, Antigravity, plus a generic adapter.
- **Ports panel:** listening ports with the process that owns each one, and quick actions to open, copy or stop it.
- **Shell support:** zsh (primary), bash and fish.
- **Languages:** English and Spanish UI. The system language is used by default.

## Requirements

- macOS 14 or later.
- Xcode with the Metal toolchain, which GPUI needs to compile its shaders:
  ```sh
  xcodebuild -runFirstLaunch
  xcodebuild -downloadComponent MetalToolchain
  ```
- [rustup](https://rustup.rs). The toolchain version is pinned in `rust-toolchain.toml` and installed automatically.
- [just](https://github.com/casey/just) (optional), which runs the shortcut tasks below.

## Getting started

```sh
git clone https://github.com/ballesterosam/ballesterm.git
cd ballesterm

# Build and run (release)
just run
# or, without just:
cargo build --release -p ballesterm-helper -p ballesterm-hook
cargo run --release -p ballesterm
```

To build an app bundle with ad hoc signing (no notarization):

```sh
just bundle                 # -> target/bundle/ballesterm.app
scripts/deploy.sh           # build and install into /Applications
```

Other tasks:

```sh
just test                   # cargo test --workspace
just bench                  # performance benchmarks, fails on >5% regression
```

> The workspace builds with `-C target-cpu=native` (`.cargo/config.toml`), so a binary built on one machine may not run on a different CPU.

Logs are written to `~/Library/Logs/ballesterm/`.

## Tech stack

- **Language:** Rust (edition 2024), in a Cargo workspace.
- **UI:** [GPUI](https://crates.io/crates/gpui), the GPU-accelerated UI framework from Zed. It renders through Metal and lays out text with CoreText. All widgets are custom-built.
- **Terminal emulation:** [`alacritty_terminal`](https://crates.io/crates/alacritty_terminal), vendored with a small patch in `vendor/`. A custom PTY reactor (kqueue) runs alongside an OSC pre-scanner that handles shell integration.
- **Processes:** the main app runs with two companions:
  - `ballesterm-helper` scans ports and processes (libproc) and detects agents.
  - `ballesterm-hook` is a tiny CLI that coding agents call through their hooks.

  They communicate over Unix sockets using line-delimited JSON.
- **Storage:** SQLite stores the command history. Configuration lives in TOML files, which are watched for changes.
- **i18n:** [Fluent](https://projectfluent.org/).

### Workspace layout

| Crate | Purpose |
| --- | --- |
| `ballesterm` | App entry point and CLI |
| `ballesterm-helper` | Helper process for ports, process tree and agent detection |
| `ballesterm-hook` | Minimal hook binary used by agents |
| `ballesterm-bench` | Benchmark harness |
| `bt-term` | PTY, emulation, blocks, OSC marks |
| `bt-ui` | GPUI views: workspace, panes, terminal, wiki, panels |
| `bt-input` | Native command-line editor |
| `bt-complete` | Completion engine and command specs |
| `bt-history` | SQLite history and search |
| `bt-wiki` | Markdown wiki: parsing, index, execution |
| `bt-agents` | Agent adapters, state tracking and quota |
| `bt-shell` | Shell integration scripts (zsh, bash, fish) |
| `bt-config` | Configuration, themes, saved sessions |
| `bt-ipc` | IPC protocol and helper supervision |
| `bt-platform` | macOS integration (notifications, accessibility, processes) |
| `bt-i18n` | Localization |

### Main dependencies

`gpui`, `alacritty_terminal`, `polling`, `rusqlite` (bundled SQLite), `pulldown-cmark`, `nucleo-matcher`, `regex`, `image`, `notify`, `serde` / `serde_json` / `toml`, `fluent-bundle`, `unicode-segmentation` / `unicode-width`, `memchr`, `libc`, `tracing`, and optionally `mimalloc`. See `Cargo.toml` and `Cargo.lock` for the full list.

## Documentation

The full technical specification is in [`SPEC.md`](SPEC.md), and the architecture decision records are in [`docs/decisions/`](docs/decisions). Both are written in Spanish.

## License

[MIT](LICENSE). The vendored `alacritty_terminal` keeps its own Apache-2.0 license.
