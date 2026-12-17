# Architecture

## Dependency graph

```
                      ┌────────────────┐
                      │  aletheia-app   │   (binary: main.rs only)
                      └───────┬────────┘
                              │
                      ┌───────▼────────┐
                      │  aletheia-ui    │   (GTK4 widget tree)
                      └──┬─────┬─────┬─┘
             ┌───────────┘     │     └───────────────┐
┌────────────▼───────┐ ┌───────▼────────┐  ┌──────────▼──────────┐
│ aletheia-storage     │ │ aletheia-icons │  │ aletheia-render-gtk  │
│ (SQLite)             │ │ (GResource)    │  │ (AST -> TextBuffer)  │
└──────────┬───────────┘ └────────────────┘  └───────────┬──────────┘
           │                                               │
           │                                     ┌─────────▼─────────┐
           │                                     │ aletheia-markdown  │
           │                                     │ (parser -> AST)    │
           │                                     └────────────────────┘
┌──────────▼───────────┐
│  aletheia-core        │   (Note / Notebook / Tag / Workspace)
└───────────────────────┘
```

Rules this graph is meant to enforce (checked by eye, not yet by CI — see
"Open questions" below):

- **`aletheia-core` depends on nothing in this workspace.** It's the
  vocabulary everything else shares. If you need a new concept that
  several crates will reference by name (e.g. a future "Attachment"
  entity), it probably belongs here.
- **`aletheia-markdown` depends on nothing in this workspace and nothing
  GUI-related.** Parsing is pure data in, data out. This is what makes it
  trivially unit-testable and reusable if Aletheia ever grows a second
  rendering target (an HTML exporter, a CLI preview, ...).
- **`aletheia-storage` depends only on `aletheia-core`.** It knows how to
  load/save the domain model; it does not know Markdown exists (notes are
  just opaque `body: String` as far as SQLite is concerned) and it
  certainly doesn't know GTK exists.
- **`aletheia-render-gtk` depends only on `aletheia-markdown`** (plus GTK
  itself). It turns parsed documents into `GtkTextBuffer` content. It does
  not know what a `Note` or a `Workspace` is — it only ever sees raw
  Markdown source text handed to it by whoever owns the `Note`.
- **`aletheia-ui` is the integration point.** It's the only crate that
  needs to know about notes *and* storage *and* rendering *and* GTK
  widgets all at once, because that's literally what a note-taking app's
  UI is.
- **`aletheia-app` is wiring only** — see its `main.rs` doc comment for the
  exact initialization order and why it matters.

## Why these specific crate boundaries?

Three reasons, in order of importance:

1. **"Someone else should be able to pick this up"** (the brief's explicit
   requirement). A crate boundary is a much stronger signal of "this is a
   self-contained concern" than a module boundary within one crate —
   `cargo doc --workspace --open` gives a new contributor a natural
   top-down map, and `cargo test -p aletheia-markdown` lets them poke at
   just the parser without needing GTK installed yet while they're still
   getting their dev environment set up.
2. **Compile-time enforcement of the dependency rules above.** It would be
   easy, in one big crate, to accidentally have the Markdown parser reach
   into a GTK type "just this once" for convenience. With separate crates,
   that's a `Cargo.toml` edit away from being impossible to even attempt —
   the compiler (really, the dependency resolver) is the enforcement
   mechanism.
3. **Parallel incremental compilation.** `aletheia-core` and
   `aletheia-markdown` change far less often than `aletheia-ui` once the
   app stabilizes; `cargo build` can reuse their compiled output across
   most `aletheia-ui`-only edits.

## Rendering pipeline (the "fast" requirement)

```
Note.body (String, raw Markdown+HTML source, the ONLY stored form)
   │
   │  aletheia_markdown::parse_document()
   ▼
Vec<Block>  (AST — aletheia-markdown::ast)
   │
   │  MarkdownBuffer::render()  (aletheia-render-gtk::buffer)
   ▼
GtkTextBuffer with GtkTextTag spans applied
   │
   │  attached to a GtkTextView
   ▼
pixels on screen
```

Two choices here are specifically about speed, and are documented in more
depth at their definition site (cross-referenced here so this file stays
the one-page map):

- **A hand-rolled, intentionally-non-CommonMark-complete parser** instead
  of pulling in a general-purpose Markdown crate — see
  `aletheia-markdown/src/lib.rs`'s module docs, "Why a hand-rolled parser?"
- **Full re-render on every change rather than incremental buffer
  diffing** — see `aletheia-render-gtk/src/buffer.rs`'s module docs,
  "Rendering strategy".

If either of these assumptions stops holding (CommonMark compliance
becomes a hard requirement; documents get large enough that full
re-render is visibly slow), that's the place to start, not a rewrite of
the surrounding crates — the AST and the `MarkdownBuffer` API are designed
so the *implementation* behind each can change without touching
`aletheia-ui`.

## State management in `aletheia-ui`

See `aletheia-ui/src/state.rs`'s module docs for the `Rc<RefCell<AppState>>`
rationale. Short version: GTK's main loop is single-threaded and
signal/callback-driven, which is exactly the environment that pattern
suits, and it avoids writing a message-passing framework before a single
pixel renders.

## The icon pack

`aletheia-icons` embeds the supplied Helix icon pack (51 SVGs in a
"default" gray colorway, 50 of them with an "accent" orange counterpart)
as a compiled GResource bundle. See that crate's `src/lib.rs` for why
icons are swapped between two pre-colored files rather than recolored at
runtime, and `IconButton` in `aletheia-ui/src/widgets/icon_button.rs` for
the widget that does the swapping on hover/toggle.

## Open questions / deliberately deferred decisions

These are real architectural forks that were decided one way for v0.1 with
a documented reason, but could reasonably go the other way later. Listed
here (rather than only in scattered doc comments) so a reviewer doing an
architecture pass sees them all in one place. Each one also has a pointer
to where the reasoning lives.

- **Hand-rolled Markdown parser vs. `pulldown-cmark`** —
  `aletheia-markdown/src/lib.rs`.
- **Full-document re-render vs. incremental buffer diffing** —
  `aletheia-render-gtk/src/buffer.rs`.
- **`Rc<RefCell<_>>` ad-hoc state vs. an Elm/Relm4-style architecture** —
  `aletheia-ui/src/state.rs`.
- **Rebuild-the-whole-widget-tree-on-change sidebar/note-list vs.
  `GtkTreeListModel`/`GtkListView`** — `aletheia-ui/src/sidebar/notebook_tree.rs`.
- **Single-instance app: what should a second `connect_activate` do?**
  Currently: builds a second window onto the same `AppState` (probably
  not actually desired — likely should `present()` the existing window
  instead). See `aletheia-app/src/main.rs`'s doc comment.
- **Two drifting copies of the theme's colors** (`aletheia-render-gtk/src/theme.rs`
  for in-buffer text styling, `aletheia-ui/resources/style.css` for
  chrome) kept in sync by eye rather than generated from one source. Fine
  at v0.1's scale; worth a small build-time codegen step if the palette
  starts changing often.
