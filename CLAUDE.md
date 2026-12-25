# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

Winc is a desktop code editor in Rust (edition 2024, toolchain pinned by `rust-toolchain.toml`). Windows come from winit; all rendering is done on the CPU by `cpui-render`, an external crate. There is no widget framework or retained UI tree.

## Commands

```bash
cargo run -- --new-instance                 # debug build; without the flag, paths are handed to an already running winc
cargo run --release -- <path>               # open a file or folder

cargo test -p winc-core                     # one crate
cargo test -p winc-app <name_filter>        # tests whose path contains the filter
cargo test -p winc-vim --test fixtures      # one integration test file
cargo xtask test                            # changed crates (vs HEAD) and their dependents; macOS/Linux only
cargo xtask test --base dev -- <filter>     # compare with another commit; arguments after -- go to the test binary
cargo xtask test --all

# What CI enforces on macOS, Linux and Windows
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
RUSTDOCFLAGS="-D warnings" cargo doc --workspace --no-deps
cargo test --workspace --locked --no-fail-fast

cargo xtask bench                           # startup, memory and scrolling against budgets; for performance-sensitive changes
```

- The workspace's `default-members` is only `crates/winc`, a thin entry point. A bare `cargo test` or `cargo clippy` therefore skips nearly everything: pass `-p` or `--workspace`.
- `cargo xtask test` first checks repository rules (layering, file size, `clippy.toml` copies) and runs no tests if one is violated. As of December 2026 seven files on `dev` exceed the size limit, so it fails on a clean checkout; use `cargo test -p <crate>` or the CI command until they are split. CI does not run these checks.
- On Linux, CI installs `zsh fish fonts-dejavu-core fonts-noto-cjk poppler-utils` for the terminal, font and PDF tests.
- `#[ignore]` tests are manual: screenshots, large-file measurements, and tests that need a remote host or an interactive Windows desktop. Screenshot tests write PNGs to `WINC_SNAPSHOT_DIR`, for example `WINC_SNAPSHOT_DIR=/tmp/shots cargo test -p winc-app shoot_git_panel -- --ignored`.

### Generated and recorded files

| After changing | Run |
| --- | --- |
| `crates/winc-syntax/languages/*.syntax` (format: `languages/README.md`) | `cargo xtask syntax`; add `--bless` to also rewrite the highlighting snapshots |
| `crates/winc-vim/fixtures/*.cases` | `cargo xtask vim-fixtures`, which records `.rec` files from a real Vim 9.1 |
| File type icons | `cargo xtask file-icons` |

## Architecture

The README has a table of crate responsibilities, and each crate and module starts with a `//!` comment (in Chinese) describing its role. Read those first.

### Layering

Internal dependencies may only point to lower layers. The allowed edges are listed in `LAYERS` in `xtask/src/dev.rs`; register any new internal dependency there or `cargo xtask test` refuses to run. Roughly, from top to bottom:

- `winc-app`: the only crate that depends on both the editor and the renderer
- `winc-editor`: headless documents, workspace, Git and formatting; `winc-layout`, `winc-theme`, `winc-keymap` and `winc-typeset`: geometry, colors, shortcuts and Markdown layout
- `winc-lsp`, `winc-search`, `winc-preview`, `winc-config`, `winc-syntax`, `winc-vim`
- `winc-core`: pure text kernel without IO or threads; `winc-backend`: file access

`winc-pty` (terminal helper), `winc-server` (runs on remote hosts) and `winc-watch` (runs in WSL) also build executables that run as separate processes. Each defines its own message protocol with the main program.

### Event, state and frame flow in `winc-app`

1. `src/winc.rs` implements winit's `ApplicationHandler` for the process. It owns all windows, routes events to the right one, and handles cross-window work such as syncing settings.
2. Each window is one `App` (`src/app.rs`). Submodules in `src/app/` add `impl App` methods by feature and keep their state in fields of `App`.
3. Shortcuts, menus and the command palette all go through `App::run_action` (`src/app/input/actions.rs`), so each command has one implementation. `Action`s and their default keys are defined in `winc-keymap`.
4. `src/view/` paints a frame from `App` state. Positions come from `winc-layout`, which is shared by painting and clicking. Painting also records clickable areas in `App::hits`, rebuilt each frame and used for hit testing.
5. Background threads report back with `UserEvent`, wrapped in an `Envelope` that names the target window. When the same job can be issued repeatedly, `app/tickets.rs` keeps only the newest result.

Tests in `src/app/snapshot/` drive a real `App` with an offscreen renderer: they simulate input, paint, and assert on state or pixels. Use these helpers for UI behavior. Test folder names must be unique per test.

### Remote paths

Files on SSH hosts are represented as virtual paths in ordinary `Path` values, so any path may be remote.

- Use `winc_backend::fs`, not `std::fs` or `Path::exists` and similar. Clippy enforces this in `winc-app`, `winc-editor` and `winc-preview`; code that is truly local-only uses an `allow` with a `reason`.
- Remote calls block on the network and must not run on the UI thread, where they fail with `WouldBlock`.
- Use `winc_config::files::canonicalize` instead of the standard one, which returns `\\?\` paths on Windows.
- Those three crates have their own `clippy.toml`, which replaces the root one. A change to the root file must be copied to all three.

### Text positions

Positions are `char` offsets, and lines and columns are 0-based. Only LF, CRLF and CR count as line breaks. One user operation produces one `Transaction`, which is one undo step. UI geometry is in logical pixels with the origin at the window's top left.

## Conventions

- Source files are limited to 1500 lines (`MAX_LINES` in `xtask/src/dev.rs`); split larger ones by responsibility.
- Code comments and docs are in Chinese, in a formal, neutral style, wrapped at 100 columns. They describe what the code does and why, not its history. Public items need docs, and `unsafe` blocks need a `SAFETY` comment.
- Interface strings go in `crates/winc-i18n/locales/{zh-CN,en-US}/*.ftl` and are read with `t!("id")`. Add both languages; tests check that they match.
- Tests check behavior, not appearance: one or two focused tests per feature at most, and none is fine. Keep tests that guard against data loss, writing to the wrong target, or state corruption. Ask before deleting or weakening a test that still applies.
- Avoid new dependencies: binary size and startup time are weighed against each one.
- The product version is only in `VERSION`, not in `Cargo.toml`. Merging into `main` starts a release (see `release/README.md`).

## Commits and pull requests

- Branch from `dev` and open pull requests against `dev`, never `main`.
- Commit subjects and PR titles use `type: subject`, without a scope, in imperative mood and printable ASCII only. CI checks them. Types: `build`, `chore`, `ci`, `docs`, `feat`, `fix`, `perf`, `refactor`, `revert`, `style`, `test`.
- Every PR must link an issue (`Fixes #123`), or it is turned into a draft. Follow `.github/pull_request_template.md`.
