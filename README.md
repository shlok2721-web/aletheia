<div align="center">
  <img src="assets/Aletheia-final.png" alt="Aletheia" width="560">

  <h1>Aletheia</h1>
  <p><strong>A focused, Markdown-first desktop workspace for your notes.</strong></p>
  <p>
    Organise notes into notebooks, write in Markdown, and read through a native GTK4 preview —
    with your content stored locally.
  </p>

  <p>
    <a href="../../actions/workflows/autofix-build.yml"><img alt="CI" src="https://img.shields.io/github/actions/workflow/status/OWNER/aletheia/autofix-build.yml?branch=main&style=flat-square&label=CI"></a>
    <img alt="Version" src="https://img.shields.io/badge/version-0.1.0-20232a?style=flat-square">
    <img alt="Platform" src="https://img.shields.io/badge/platform-Linux-20232a?style=flat-square">
    <img alt="Architecture" src="https://img.shields.io/badge/architecture-x86--64-20232a?style=flat-square">
    <img alt="Built with Rust" src="https://img.shields.io/badge/built%20with-Rust-20232a?style=flat-square&logo=rust">
    <img alt="GTK" src="https://img.shields.io/badge/UI-GTK4-20232a?style=flat-square">
    <img alt="Storage" src="https://img.shields.io/badge/storage-SQLite-20232a?style=flat-square&logo=sqlite">
    <a href="LICENSE"><img alt="License: MIT" src="https://img.shields.io/badge/license-MIT-20232a?style=flat-square"></a>
  </p>

  <p>
    <a href="#features">Features</a> &nbsp;·&nbsp;
    <a href="../../releases/latest">Latest release</a> &nbsp;·&nbsp;
    <a href="#installation">Installation</a> &nbsp;·&nbsp;
    <a href="#markdown-support">Markdown</a> &nbsp;·&nbsp;
    <a href="#keyboard-shortcuts">Shortcuts</a> &nbsp;·&nbsp;
    <a href="#configuration-and-data">Data &amp; configuration</a>
  </p>
</div>

---

## Overview

Aletheia is a native Linux note-taking application built around a simple workflow: keep notes in notebooks, write in Markdown, and switch between source and a carefully styled reading view. The main window brings the notebook tree, note list, and editor together in one workspace.

Notes are stored on the local machine in a SQLite database. Markdown remains the source of truth for each note; Aletheia parses it into a structured document and renders that document with GTK rather than embedding a browser engine.

<table>
  <tr>
    <td width="33%" valign="top">
      <strong>Markdown-first</strong><br>
      Edit source directly or read a rendered preview, with formatting actions available from the toolbar and keyboard.
    </td>
    <td width="33%" valign="top">
      <strong>Local by design</strong><br>
      Notes and workspace data are persisted locally in SQLite. No hosted account or remote notes service is required.
    </td>
    <td width="33%" valign="top">
      <strong>Native desktop UI</strong><br>
      Built with Rust, GTK4, and GtkSourceView 5 for a responsive Linux desktop experience.
    </td>
  </tr>
</table>

## Screenshots

The repository currently includes the Aletheia wordmark. Application screenshots can be added to `assets/screenshots/` as the interface is finalised.

<!--
Enable these examples when the corresponding image files have been added:

![Aletheia workspace](assets/screenshots/workspace.png)
![Markdown editor](assets/screenshots/editor.png)
![Rendered note preview](assets/screenshots/preview.png)
![Notebook and tag navigation](assets/screenshots/navigation.png)
-->

---

## Features

### Notes and notebooks

- Three-panel workspace: notebook navigation, note list, and editor.
- Create and delete notes, rename notes, and move notes between notebooks.
- Pin or favourite important notes.
- Organise notes with tags; filter the tag list and remove tags.
- Sort the note list, including pinned-first and recently updated ordering.
- A welcome note is created on first launch.
- Notebook expansion state and workspace changes are persisted.

### Writing and editing

- Switch between **Edit** and **Read** modes (`Ctrl+E`).
- Debounced autosave for note edits.
- Formatting toolbar for common inline and block Markdown actions.
- Bold, italic, underline, strikethrough, highlight, inline code, links, superscript, and subscript.
- Headings, bulleted lists, numbered lists, task lists, quotes, code blocks, tables, images, and horizontal separators.
- Indent and outdent list content; pressing Enter continues a list where applicable.
- Undo and redo for source-buffer text edits.
- Adjustable reading width and text alignment options.

### Search

- Search across note titles and bodies using SQLite FTS5.
- Find and replace within the current note.
- Search results are handled locally by the application.

### Rendered Markdown and HTML subset

The preview renders headings, paragraphs, emphasis, lists, task lists, blockquotes, code blocks, links, images, thematic breaks, and pipe tables. Tables and images are rendered as native GTK widgets. Table columns can be resized; image width can be adjusted from the preview and stored back in the Markdown source.

Aletheia also supports a deliberately limited, safe subset of inline and block HTML. Common formatting tags, links, images, semantic wrappers, lists, blockquotes, code blocks, and tables are recognised. Unsupported markup is not treated as executable browser content: scripts, stylesheets, embedded frames, and event handlers are not run.

### Private notes vault

- A separate, passphrase-protected vault for notes that should not live in the regular workspace database.
- Vault contents are encrypted at rest with an Argon2id-derived key and XChaCha20-Poly1305 authenticated encryption.
- Create, unlock, lock, and change the vault passphrase from the vault interface.

### Separate multi-file text editor

Aletheia includes a separate text-editor window for files outside the notes database:

- Multiple file tabs, with saved tab and cursor/scroll state.
- GtkSourceView syntax colouring and line numbers.
- Markdown files open in rendered view; `Ctrl+E` switches to the source editor.
- Large files are loaded progressively so the first part can be viewed while the rest is indexed and loaded.
- Find and replace, go to line or percentage, and standard editing shortcuts.

This mode does not read or modify the notes database.

---

## Installation

Aletheia currently targets **Linux x86-64**. The installer supports Ubuntu and Ubuntu-based distributions with an Ubuntu-specific release asset, and uses the generic Linux x86-64 asset on other distributions. Release archives are expected to be uploaded to the project's GitHub Releases page; until the first release and its assets are published, use the source installer.

> **Before publishing:** replace `OWNER/aletheia` in `scripts/install.sh`, the CI badge, and the commands below with the published GitHub owner/repository slug.

### Install the latest release

The <a href="../../releases/latest">latest release</a> installer checks GitHub for the latest non-draft, non-prerelease release and selects an archive for the current system. It installs the application, icon theme files, and desktop launcher for the current user.

```bash
curl -fsSL https://raw.githubusercontent.com/OWNER/aletheia/main/scripts/install.sh | bash
```

Asset selection:

| Detected system | Preferred release asset | Fallback |
|---|---|---|
| Ubuntu / Ubuntu-based | `aletheia-ubuntu-x86_64.tar.xz` | `aletheia-linux-x86_64.tar.xz` |
| Arch-based, Fedora, Debian, and other Linux x86-64 | `aletheia-linux-x86_64.tar.xz` | — |

The installer downloads the archive directly from the latest GitHub release. It does not clone the source repository in release mode.

### Build and install from source

The source installer installs the Linux development packages it needs, installs the stable Rust toolchain with `rustup` if `rustup` is missing, clones the repository into a temporary directory, downloads Rust crates through Cargo, builds the release binary, and installs the application. The temporary clone and build directory are removed automatically when the installer exits.

```bash
curl -fsSL https://raw.githubusercontent.com/OWNER/aletheia/main/scripts/install.sh | bash -s -- --source
```

The installer uses the system package manager (`apt`, `dnf`, or `pacman`) and may request administrator authentication to install GTK development packages. Rust itself is installed for the current user. The application is installed under `~/.local` and does not require running Aletheia as root.

### Installed locations

| Component | Default location |
|---|---|
| Executable | `~/.local/bin/aletheia` |
| Desktop launcher | `~/.local/share/applications/org.aletheia.Aletheia.desktop` |
| Application icons | `~/.local/share/icons/hicolor/` |
| Notes database | `~/.local/share/aletheia/aletheia.db` |
| UI settings | `~/.config/aletheia/ui.conf` |
| Custom UI stylesheet | `~/.config/aletheia/user.css` |
| Text-editor session | `~/.config/aletheia/text-editor.json` |

`XDG_DATA_HOME` and the standard per-user data/config locations are respected. If `~/.local/bin` is not on your `PATH`, launch Aletheia from the application menu or add that directory to your shell's `PATH`.

### Release archive format

Upload the following assets to each GitHub release when they are available:

- `aletheia-ubuntu-x86_64.tar.xz` — built on the supported Ubuntu baseline.
- `aletheia-linux-x86_64.tar.xz` — generic Linux x86-64 build for non-Ubuntu distributions.

Each archive must contain these paths at its root:

```text
aletheia
hicolor/
  16x16/
  22x22/
  24x24/
  32x32/
  48x48/
  64x64/
  128x128/
  256x256/
  512x512/
  scalable/
```

The `hicolor/` directory is copied from `crates/aletheia-app/data/icons/hicolor/`. The installer creates the desktop launcher itself, so a `.desktop` file is not required inside the archive.

Build a release archive from a prepared Linux build with:

```bash
./scripts/package-release.sh linux
```

For an Ubuntu-specific archive, run this on the intended Ubuntu build environment:

```bash
./scripts/package-release.sh ubuntu
```

The generic binary must be built against a glibc/GTK baseline compatible with the Linux distributions you intend to support. A binary compiled on a rolling-release system may not run on an older distribution. Release archives are native dynamically linked Linux applications; GTK4 and GtkSourceView 5 runtime libraries must be available on the target system.

---

## Build manually

### Requirements

- Linux x86-64.
- GTK 4.12 or newer development files.
- GtkSourceView 5 development files.
- GLib development tools, including `glib-compile-resources`.
- A C compiler and build tools (`gcc`/`clang`, `make`).
- `pkg-config` (or `pkgconf`).
- Stable Rust and Cargo. The workspace declares Rust 1.78 as its minimum version and includes `rust-toolchain.toml` to select the stable channel.

### System packages

**Ubuntu / Debian** (use a release that provides GTK 4.12 or newer):

```bash
sudo apt update
sudo apt install -y \
  build-essential pkg-config git curl ca-certificates \
  libgtk-4-dev libgtksourceview-5-dev \
  libglib2.0-dev libglib2.0-dev-bin
```

**Fedora:**

```bash
sudo dnf install -y \
  gcc make pkgconf-pkg-config git curl ca-certificates \
  gtk4-devel gtksourceview5-devel glib2-devel
```

**Arch Linux and Arch-based distributions:**

```bash
sudo pacman -S --needed \
  base-devel pkgconf git curl ca-certificates \
  gtk4 gtksourceview5 glib2
```

### Compile and launch

From the repository root:

```bash
cargo build --release --locked -p aletheia-app
./target/release/aletheia
```

For a faster development build:

```bash
cargo run --bin aletheia
```

### Run tests and checks

```bash
cargo test --workspace --all-targets --all-features
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features
```

---

## Using the text editor

Open one or more external files in the separate multi-tab editor:

```bash
aletheia --text-editor notes.md draft.txt source.rs
```

Open a file directly with the default Aletheia file handler:

```bash
aletheia ./notes.md
```

When `--text-editor` is started without file arguments, the previous editor session is restored. Markdown files open in the rendered view by default; use `Ctrl+E` to switch to source editing.

---

## Markdown support

Aletheia implements a purpose-built Markdown parser for the syntax used by the application. It is **not a complete CommonMark implementation**. The supported syntax is summarised below.

| Type | Supported syntax |
|---|---|
| Headings | ATX headings `#` through `######` |
| Text | Paragraphs, bold, italic, strikethrough, inline code, highlight |
| Inline HTML | Underline, mark, superscript, subscript, links, images, keyboard text, and common semantic tags |
| Lists | Unordered, ordered, nested, and task lists |
| Blocks | Blockquotes, fenced code blocks, thematic breaks |
| Tables | Pipe tables with optional alignment row |
| Links and images | Markdown links and images, optional image width metadata |

The HTML parser is a whitelist, not a general-purpose browser. Unsupported tags or attributes are retained as inert content where applicable. HTML scripts, stylesheets, event handlers, and embedded frames are never executed.

---

## Keyboard shortcuts

The main notes window supports the following shortcuts. The in-app **Settings → Keyboard shortcuts** page contains the complete current list, including the separate text-editor window.

| Action | Shortcut |
|---|---|
| New note | `Ctrl+N` |
| Find in current note | `Ctrl+F` |
| Find and replace in current note | `Ctrl+H` |
| Search all notes | `Ctrl+Shift+F` |
| Switch Read / Edit | `Ctrl+E` |
| Toggle notebook panel | `Ctrl+1` |
| Toggle notes panel | `Ctrl+2` |
| Fullscreen | `F11` |
| Open settings | `Ctrl+,` |
| Show keyboard shortcuts | `Ctrl+/` |
| Bold / Italic / Underline | `Ctrl+B` / `Ctrl+I` / `Ctrl+U` |
| Insert link | `Ctrl+K` |
| Strikethrough | `Ctrl+Shift+X` |
| Highlight | `Ctrl+Shift+M` |
| Cycle heading level | `Ctrl+Shift+H` |
| Bulleted / numbered / task list | `Ctrl+Shift+L` / `Ctrl+Shift+O` / `Ctrl+Shift+T` |
| Quote / code block | `Ctrl+Shift+Q` / `Ctrl+Alt+C` |
| Insert table / image | `Ctrl+Alt+T` / `Ctrl+Shift+I` |
| Undo / Redo | `Ctrl+Z` / `Ctrl+Y` |

---

## Configuration and data

Aletheia uses standard per-user Linux directories. The default locations are:

| Data | Location |
|---|---|
| Notes database | `~/.local/share/aletheia/aletheia.db` |
| Encrypted vault file | `~/.local/share/aletheia/vault.bin` |
| UI configuration | `~/.config/aletheia/ui.conf` |
| User stylesheet | `~/.config/aletheia/user.css` |
| Text-editor session | `~/.config/aletheia/text-editor.json` |

The notes database is separate from files opened in the text-editor window. Back up the database and any externally referenced image files as part of your own backup routine.

---

## Current limitations

- Linux x86-64 is the currently documented release target; other architectures are not covered by the release installer.
- The Markdown parser intentionally covers a practical subset rather than full CommonMark edge-case behaviour.
- HTML support is deliberately restricted and does not provide browser scripting or styling.
- Images are referenced from Markdown rather than copied into the notes database. Remote image loading depends on the available GIO backend.
- Light theme support is not implemented in the current project snapshot.
- Drag-and-drop reordering of notebooks and notes is not exposed in the UI yet.
- Advanced HTML constructs, including interactive `<details>` controls and complex table-cell spans, are not implemented.

Aletheia is an early-stage `0.1.0` project. Features and interfaces may change as the application is built, tested, and polished. The `HANDOFF.md` included with this source snapshot records that the full workspace had not yet been compiled or exercised in a desktop session when that handoff was written. Confirm the current CI result, complete a release build, and test the GUI on a GTK desktop before publishing release binaries.

---

## Project structure

```text
crates/
  aletheia-core        Domain model: notes, notebooks, tags, workspace
  aletheia-markdown    Markdown and whitelisted-HTML parser
  aletheia-storage     SQLite persistence, migrations, and FTS5 search
  aletheia-icons       Compiled GTK icon resource bundle
  aletheia-render-gtk  Markdown AST to styled GTK text widgets
  aletheia-ui          Main UI, editor, settings, and text-editor window
  aletheia-app         Application entry point and binary

assets/
  Aletheia-final.png   Project wordmark

scripts/
  install.sh           Latest-release installer and source installer
  package-release.sh   Creates a release archive from a release build
```

For crate boundaries and design rationale, see [ARCHITECTURE.md](ARCHITECTURE.md). For development conventions, see [CONTRIBUTING.md](CONTRIBUTING.md).

---

## License

Aletheia is released under the [MIT License](LICENSE).

<div align="center">
  <sub>Aletheia — a quiet place for your notes.</sub>
</div>
