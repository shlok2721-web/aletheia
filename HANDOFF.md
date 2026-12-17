# HANDOFF

Read this before touching anything. It's the single place that says: what
exists, what's untested, what's risky, and what to do next — so whoever
picks this up (including a future session of whoever is reading this now)
doesn't have to reverse-engineer intent from code.

**Status as of this writing: the entire workspace has been written but
never compiled.** It was authored in an environment with no Rust toolchain
and no GTK4/display server available — every file is believed-correct
based on careful reading of gtk4-rs/rusqlite/etc. API shapes, but **the
very first thing to do is `cargo build --workspace` and work through
whatever errors come up.** That is expected, not a sign anything is
fundamentally wrong. See "Most likely first compile errors" below for a
prioritized list of exactly where to look.

## Latest pass: stack-overflow fix + feature completion (NOT compiled)

**The crash.** `aletheia-markdown/src/block.rs::parse_list` computed an
item's content with `strip_indent(line, marker.width)`, but `strip_indent`
only removes *whitespace* — it can never remove the `-` / `1.` marker. So
the item text was still `- foo`, the item was parsed as a list again, and
that recursed forever (`thread 'main' has overflowed its stack`). Any
bullet / numbered / task list rendered in preview, or typed and previewed,
triggered it. Fixed by slicing past the marker by byte width
(`line.get(marker.width..)`); regression tests added at the bottom of
`block.rs`. SQLite was not involved (storage code and schema reviewed; no
problems found). Defensive depth caps were also added to the sidebar tree
and note-list notebook flattening so a corrupt (cyclic) database can never
cause a stack overflow there either.

**Features added** (all in `aletheia-ui` + `AppState`):
search (Ctrl+F, FTS5, titles+bodies), delete note (list menu + details
popover, with confirm), pin / favourite (header icons + list menu), move
note between notebooks (list menu), working tags (chips + popover in the
editor, TAGS section in the sidebar with filter and delete), clickable
links in preview, Enter-continues-lists, Ctrl+B/I/U/K, smart-toggle toolbar
with active-state highlighting, Indent/Outdent, sort modes, note previews,
empty states, welcome note on first launch (`PRAGMA user_version`),
Ctrl+E (read/edit), F11, and re-launch now presents the existing window.
Dead toolbar/header buttons were removed rather than left inert.

**Still open:** drag-and-drop reordering, images in preview (placeholder
text), real table grid, notebook-level "new note here" shortcut, light
theme. Everything above is untested at runtime: first step is still
`cargo build --workspace` and `cargo test --workspace`.

## Read order for getting oriented

1. `README.md` — prerequisites and how to build/run.
2. `ARCHITECTURE.md` — the crate dependency graph and *why* the boundaries
   are where they are.
3. This file, in full.
4. Then the crates themselves, in this order (each builds on the last):
   `aletheia-core` → `aletheia-markdown` → `aletheia-storage` →
   `aletheia-icons` → `aletheia-render-gtk` → `aletheia-ui` →
   `aletheia-app`. Every crate's `src/lib.rs` has module-level docs
   explaining its own design; start there before diving into individual
   files.

## What's actually done

- **`aletheia-core`**: complete for v0.1's needs. Note/Notebook/Tag types,
  a `Workspace` in-memory index with tree operations (cycle detection on
  re-parenting, ancestor chains, child lookups), unit tested.
- **`aletheia-markdown`**: a complete hand-rolled parser for the documented
  syntax subset (see its `lib.rs`). Heavily unit tested (block.rs and
  inline.rs each have their own test modules, plus integration tests in
  lib.rs). This is the crate I'd trust most without having compiled it —
  it's pure data transformation with no GTK/SQL surface area to get wrong.
- **`aletheia-storage`**: SQLite schema (one migration so far), repository
  CRUD for all three entity kinds, FTS5 search with prefix-matching and
  query sanitization, all unit tested against an in-memory database.
- **`aletheia-icons`**: GResource manifest generated from (and verified
  byte-for-byte against, via a one-off check during authoring — see
  `scripts/regen_gresource_xml.sh`) the actual 51 SVG files on disk. The
  `IconName` enum's 51 variants were diffed against the filesystem listing
  to confirm an exact match.
- **`aletheia-render-gtk`**: tag table + full block/inline renderer.
  Tables/images/thematic-breaks are intentionally simplified approximations
  (see "Known gaps" below) — everything else (headings, emphasis, lists
  incl. task lists, blockquotes, code, links) renders through real
  `GtkTextTag`s.
- **`aletheia-ui`**: titlebar, sidebar (notebook tree with expand/collapse
  persisted back to storage), note list (sort pinned-first /
  recently-updated, relative timestamps), editor pane (breadcrumb, title
  entry, Source/Preview toggle, debounced autosave, a ~20-button formatting
  toolbar wired to real text insertion/wrapping), CSS theme file matching
  the reference screenshot as closely as I could get it by eye. All panels
  wired together in `app_window.rs`.
- **`aletheia-app`**: binary wiring, per-OS data directory resolution, a
  fatal-error dialog if the database fails to open.

## Known gaps / simplifications (all intentional, all documented at their
## definition site — this is the index, not the full explanation)

- Links don't actually open a URL on click yet (`MarkdownBuffer::href_at_iter`
  exists for `aletheia-ui` to call from a click gesture on the preview
  `TextView`, but that gesture isn't wired up yet). Small, well-scoped
  follow-up — see `aletheia-render-gtk/src/buffer.rs` module docs.
- Images render as a `[image: alt text]` placeholder, not actually
  displayed. Needs `GtkTextChildAnchor` + async texture loading. Same file.
- Tables render as padded monospace-ish text columns, not a real grid.
- Thematic breaks (`---`) render as a line of `─` characters, not a drawn
  rule.
- Toolbar buttons don't light up based on "is the cursor inside bold text
  right now" — `Toolbar::set_active` exists but nothing calls it yet (needs
  a cursor-position → active-tags-at-iter check wired to the source
  buffer's `notify::cursor-position` or mark-set signal).
- No undo/redo for anything *other* than the source `GtkTextBuffer`'s own
  text edits (which get it for free via `set_enable_undo(true)`) — e.g.
  deleting a notebook isn't undoable.
- No seed data / onboarding — a brand new database is just empty. Probably
  wants at least a "Welcome to Aletheia" note created on first launch.
- No drag-and-drop reordering in the sidebar or note list (the data model
  supports it — `Notebook::sort_order`, `Note::manual_order` — the UI
  doesn't expose it yet).
- No delete UI at all yet for notes/notebooks/tags (the storage layer
  supports all three; nothing in `aletheia-ui` calls `delete_note` /
  `delete_notebook` / `delete_tag`). This is probably the single
  highest-priority missing feature for a usable app — see "Suggested next
  steps."
- `aletheia-ui::actions::install`'s `app.new-note` GAction is a stub that
  only logs — the real "create a note" logic lives directly in
  `app_window.rs`'s titlebar-button handler and `notelist::NoteList`'s
  add-button handler instead. These should probably be unified (see that
  module's doc comment).
- Single-instance re-activation (`connect_activate` firing a second time)
  currently builds a second window rather than presenting the existing
  one — see `aletheia-app/src/main.rs`.
- Search (`Store::search`) is fully implemented in `aletheia-storage` but
  not wired into any UI yet — the search icon buttons in the titlebar/
  sidebar/editor header are currently inert placeholders.
- Tag UI ("+ Tags" in the breadcrumb) is a static label, not a working
  tag picker/editor, even though `aletheia-core`/`aletheia-storage` fully
  support tags.
- `libadwaita` and `sourceview5` are available at the workspace dependency
  level but not yet used anywhere — see the note in
  `aletheia-ui/Cargo.toml` for the planned use of each.

## Most likely first compile errors (check these first, in roughly this
## order of likelihood)

None of this code has seen a compiler. gtk4-rs's exact method
names/signatures/builder-property types have shifted across minor
versions, and the above was written from careful recollection + API
pattern-matching, not a live compiler. Expect to spend real time here —
that's normal, not a sign of a deeper design problem. In rough order of
where I'd look first:

1. **`gtk::TextTag::builder()` property types**, in
   `aletheia-render-gtk/src/tags.rs`. Things like `.weight(pango::Weight::Bold.into())`,
   `.scale(f64)`, `.rise(i32)`, `.underline(pango::Underline::Single)` —
   double-check each against the installed gtk4-rs version's generated
   docs (`cargo doc -p gtk4 --open`, then look at `TextTagBuilder`). These
   are mechanical fixes (wrong type → compiler tells you immediately), not
   logic bugs.
2. **`TextBuffer::insert_with_tags`'s exact signature** — whether tags are
   passed as `&[&TextTag]` and whether `TextIter` needs to be `&mut` — in
   `aletheia-render-gtk/src/buffer.rs::insert`.
3. **`glib_build_tools::compile_resources`'s exact argument order/types**
   in `aletheia-icons/build.rs`, and whether
   `gio::resources_register_include!` takes the filename as I've written
   it (relative to `OUT_DIR`) — this is the standard gtk4-rs-book pattern
   but double check against whatever gtk4-rs version actually resolves.
4. **`gtk::Image::set_resource`** (used in `IconButton` for the hover/
   toggle swap) — confirm this method exists on `gtk::Image` in the
   resolved version vs. needing `Image::from_resource` + replacing the
   whole widget instead.
5. **`EventControllerMotion::connect_enter`/`connect_leave` closure
   signatures** in `icon_button.rs` — the exact parameter list
   (`(f64, f64)` for enter, none for leave) is from memory.
6. **`gtk::MessageDialog`** in `aletheia-app/src/main.rs` may be deprecated
   (in favor of `gtk::AlertDialog`) depending on the resolved GTK4 minor
   version pinned by the `v4_12` feature — a deprecation warning is fine;
   if it's a hard error, swap to `AlertDialog`.
7. **`rusqlite`'s `bundled` feature** needs a C compiler on `PATH`
   (`build-essential` / `gcc`) — if the build fails during `cc` invocation
   rather than with a Rust error, that's the toolchain, not the code.
8. Any place a closure captures `self.clone()` recursively (the sidebar's
   expand/collapse handler in particular, `notebook_tree.rs::build_row`) —
   double check there's no reference cycle causing a leak (there shouldn't
   be: `NotebookTree`'s `Rc<Inner>` is only held by the widget tree's
   closures and the panel that owns it, no closure holds an `Rc` back to
   something that holds it in turn) — but this is exactly the kind of
   thing worth a second pair of eyes on first read.

None of the above should take more than a focused hour or two for someone
comfortable with Rust + a quick skim of gtk4-rs's docs; it's the kind of
friction you'd hit writing this code live against a compiler anyway, just
front-loaded into one pass instead of spread across the original writing
session.

## Suggested next steps, roughly in priority order

1. Get it compiling (see above).
2. Run it, compare against the reference screenshot, fix visual
   discrepancies in `aletheia-ui/resources/style.css` and the widget
   layout code — this was all written "blind" (no ability to render and
   look at it), so treat the current state as a strong first draft of the
   visual design, not a pixel-perfect match yet.
3. Wire up note/notebook/tag **deletion** in the UI (highest-value missing
   feature — see "Known gaps").
4. Wire up link-click-to-open (small, mentioned above).
5. Wire up the search UI against `Store::search` (the backend is done).
6. Tag picker UI.
7. Then: images, real tables, cursor-context-aware toolbar highlighting,
   drag-and-drop reordering, onboarding/seed data — roughly in that order
   of value-for-effort, but reasonable people could disagree on ordering
   past #3-#5.

## Conventions to keep following

- Every public item gets a doc comment explaining *why*, not just *what*
  (the existing code is full of examples). Please keep doing this — it's
  the main thing that makes a crate-by-crate handoff actually work.
- Keep the dependency-direction rules in `ARCHITECTURE.md` intact. If
  you're tempted to `use aletheia_core` from `aletheia-markdown`, or
  `use gtk` from `aletheia-markdown`/`aletheia-core`, stop and reconsider
  — that's very likely a sign the new code belongs in a different crate.
- New migrations go in `aletheia-storage/src/migrations/NNNN_*.sql` and
  get appended to the `MIGRATIONS` array in `migrations.rs` — never edit
  an existing migration file once it's been run against a real database
  (even your own dev database counts).
- If you add/remove an icon file, run
  `crates/aletheia-icons/scripts/regen_gresource_xml.sh` and update the
  `icon_enum!` macro invocation in `aletheia-icons/src/lib.rs` to match —
  there's a unit test (`all_contains_every_variant_exactly_once`) that
  pins the count, bump it.
- Prefer adding a new crate-internal module over growing `aletheia-ui`'s
  existing files much further — `editor/mod.rs` in particular is already
  the largest file in the workspace; if it grows substantially, consider
  splitting autosave/toolbar-wiring/view-mode-toggling into their own
  submodules the way `editor/toolbar.rs` already is.
