# Aletheia
<img src="assets/Aletheia.png" alt="Aletheia" style="background: transparent;">

A fast, Markdown-first note-taking app with support for a small, safe
subset of inline/block HTML, built on GTK4, written in Rust.

Aletheia's UI is modeled closely on a specific reference design (a
three-column layout: notebook tree → note list → editor, dark theme,
warm-orange accent) — see `ARCHITECTURE.md` for the full breakdown and
`HANDOFF.md` for exactly what's implemented vs. still open.

**This repository has never been compiled.** It was written crate-by-crate
without a local Rust/GTK toolchain available to the author; all building,
compiling, and first-run debugging happens on your machine via the
instructions below. **Read `HANDOFF.md` before you start** — it lists the
specific places most likely to need a small fix to compile cleanly.

## Prerequisites

- Rust (stable), via [rustup](https://rustup.rs). `rust-toolchain.toml` at
  the repo root pins the channel; `rustup` will pick it up automatically.
- GTK4 development headers (≥ 4.12) and GLib dev tools, specifically:
  - `libgtk-4-dev`
  - `libadwaita-1-dev`
  - `libgtksourceview-5-dev`
  - `glib2.0-dev` / `libglib2.0-dev-bin` (provides `glib-compile-resources`,
    needed by `aletheia-icons`'s build script)
  - (Debian/Ubuntu package names above; Fedora equivalents are roughly
    `gtk4-devel`, `libadwaita-devel`, `gtksourceview5-devel`, `glib2-devel`.
    Exact package names vary by distro/version — if `cargo build` fails
    with a `pkg-config` error naming one of these libraries, that's what
    to install.)
- A C toolchain (for `rusqlite`'s `bundled` feature, which compiles SQLite
  from source — this means you do **not** need `libsqlite3-dev` installed
  separately, but you do need `cc`/`gcc` or equivalent).

## Build & run

```sh
cargo build --workspace
cargo run --bin aletheia
```

First run creates `~/.local/share/aletheia/aletheia.db` (Linux; see
`aletheia-app/src/main.rs::app_data_dir` for the exact per-OS logic via the
`dirs` crate) with an empty schema — the app starts with no notebooks or
notes. There is no seed-data/onboarding flow yet (see HANDOFF.md).

## Text editor mode

```sh
cargo run --bin aletheia -- --text-editor [file ...]
```

A multi-tab editor for external files only (the notes database is not
touched). Open tabs and caret/scroll positions are restored on the next
launch; tabs you don't switch to are not read. Big files open instantly and
fill in progressively. Shortcuts: Ctrl+O open, Ctrl+S save, Ctrl+W close tab,
Ctrl+Tab switch, Ctrl+G go to line or `75%`, Ctrl+F / Ctrl+H find / replace.

## Running tests

```sh
cargo test --workspace --all-targets --all-features
```

The workspace's data, parsing, storage, rendering helpers, UI helpers, and
text editor's chunk planner / worker-channel handling have unit tests that do
not require a display server. The GTK-bound parts of `aletheia-render-gtk`
and `aletheia-ui` deliberately avoid constructing GTK widgets in unit tests
(see `aletheia-render-gtk/src/lib.rs`); widget integration and visual behavior
still need to be checked by running the app.

## Workspace layout

```
crates/
  aletheia-core        — domain model (Note, Notebook, Tag, Workspace). No GUI/IO deps.
  aletheia-markdown     — Markdown + whitelisted-HTML parser -> AST. No GUI deps.
  aletheia-storage      — SQLite persistence (rusqlite + FTS5 search).
  aletheia-icons        — embeds the Helix icon pack as a GResource bundle.
  aletheia-render-gtk   — AST -> styled GtkTextBuffer.
  aletheia-ui           — the actual widget tree (sidebar/note list/editor/titlebar).
  aletheia-app          — the `aletheia` binary; wires everything together.
```

Read them in that order when getting oriented — each one only depends on
the ones above it in the list (see `ARCHITECTURE.md` for the precise
dependency graph and the reasoning behind the boundaries).

## Where the design reference lives

The UI was built to match a reference screenshot (a dark-themed notes app)
supplied with the original project brief. It is not re-included in this
repo (binary screenshot, not source) — if you don't have it, the CSS at
`crates/aletheia-ui/resources/style.css` and the doc comments throughout
`crates/aletheia-ui/src/` describe what it looked like and why each color/
layout choice was made.

The icon pack (`crates/aletheia-icons/assets/icons/`) was supplied
alongside that screenshot and is already fully wired in.

## License

MIT (see `license.workspace` in the root `Cargo.toml`; a `LICENSE` file
with the full text has not been added yet — add one before any public
release).
