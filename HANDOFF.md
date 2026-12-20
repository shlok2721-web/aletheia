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

## Unified file window: Markdown viewer merged into the text editor (NOT compiled)

Source-only; first step is still `cargo build --workspace`.
- `aletheia <file>` (no flag) and `xdg-open file.md` now open the **text editor
  window** (`texteditor/`), not `mdfile`. `--text-editor` just selects the
  separate app id and restores the saved tabs when no files are given.
- `.md/.markdown/...` tabs own a `Preview` (`texteditor/doc.rs`): `Doc::widget`
  is a `gtk::Stack` with `edit` (coloured sourceview) and `view` (rendered
  `MarkdownBuffer`). They open rendered; Ctrl+E toggles, Esc (source) returns to
  the rendered view, Home/End jump in the rendered view. Mode is saved per tab
  (`TabState::edit`). Big files stay in source (read-only) until loaded.
- Find bar follows the mode (`point_find_bar_at_active`): preview = search only,
  source = search + replace. `DocEvent::{Mode,Rendered}` keep it in sync.
- Replace box fix (`widgets/find_bar.rs`): the replace *row/entry* used to be made
  insensitive whenever the target was not editable at that moment (loading,
  rendered view) which looked like an unclickable box. Now only the Replace /
  Replace All *buttons* are gated (`FindBar::set_editable`); Enter in the replace
  field replaces, Ctrl+Enter replaces all.
- Scheme parse error fixed (`render-gtk/src/scheme.rs`): an XML comment contained
  `--text-editor` (a double hyphen is illegal in XML comments), so GtkSourceView
  dropped the whole generated scheme file. A unit test guards it. The bad file on
  disk is rewritten at the next start (`style::apply_editor_theme`).
- `mdfile.rs` is now unused (kept, documented as superseded).

## Find/replace performance + big-file Replace All (NOT compiled)

- `search.rs`: regex-crate engine (`Matcher`), incremental char offsets, 2M match cap.
- `find_bar.rs`: only matches inside the visible area (+ the active one) are tagged,
  repainted on scroll (`hook_scrolling` / `paint_visible`); the view only scrolls
  if the match is off-screen; Replace All = one buffer edit (single undo step).
- `bigfile::SMALL_FILE_BYTES` is 64 MiB; only larger files use the chunked loader.
- Replace All while a big file is still loading (`FindBar::set_deferred_replace`):
  `Doc::replace_all_on_disk` streams the file through `Matcher` on a worker thread
  (8 MiB blocks cut after a newline) into `.name.aletheia-replace`, renames the
  original to `.name.aletheia-undo`, the new file into place, then `reload()`s.
  Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y swap the two files (`disk_swap`) while the buffer's
  own undo history is empty. The backup is deleted on save, tab close and quit.
- Only the current tab is ever touched; other tabs stay unloaded.

## Text editor mode: `aletheia --text-editor [files…]` (NOT compiled)

Source-only. First step is still `cargo build --workspace` (Cargo.lock needs
to pick up `sourceview5`, now a dependency of `aletheia-ui`).

- Separate mode and application id (`org.aletheia.Aletheia.TextEditor`): no
  SQLite, no Markdown rendering. **Tabs were removed from the normal notes
  editor** (`editor/mod.rs`, `UiConfig::open_tabs/active_tab`); they live only in
  `aletheia-ui/src/texteditor/`.
- `texteditor/tabs.rs` (the old tab bar, now path-based with close veto),
  `doc.rs` (per-file `sourceview5` buffer + progressive loader), `bigfile.rs`
  (GTK-free chunk index + unit tests), `session.rs` (open tabs / active tab /
  caret + scroll line in `~/.config/aletheia/text-editor.json`, unit test),
  `mod.rs` (window, shortcuts, status bar).
- Unrendered text colours: `scheme.rs` now emits the real GtkSourceView ids
  (`def:heading`, `def:emphasis`, `def:inline-code`, …) from the palette; the
  views load that scheme.
- Big files: first ~160 KiB is shown immediately; a thread indexes the rest;
  unloaded chunks are padded with one empty line per line (line numbers and
  scrollbar are right); chunks are swapped in viewport-first. Ctrl+G jumps to a
  line or `NN%`; its destination loads first. A file is read-only until fully
  loaded. Known limits: memory is ~ one text-buffer line per file line, so
  multi-GB files with hundreds of millions of lines are heavy; non-UTF-8 files
  open read-only.
- Eyeball first: scroll position stability while chunks above the viewport are
  replaced, `Key::End` while loading, and the `def:*` colours in Markdown.

## Premium Neutral UI pass (NOT compiled)

Source-only. Summary of what changed:
- `style.css` rewritten: neutral hairline surfaces, no glows/gradients on
  controls, accent only as a 2px selection bar, caret, links, switches and
  active-format state. New `al-settings`, `al-card`, `al-segmented` classes.
- `style.rs`: neutral selection/hover (translucent white), seamless pane
  handles (`.al-pane-outer` / `.al-pane-inner`), titlebar 44px.
- `config.rs`: `heading_align`, `text_align`, `content_width`, `theme_rev`
  (old `ui.conf` colours are reset once to the new palette).
- `settings.rs`: card-based General page with Heading alignment, Text
  alignment (incl. Justify) and Reading width.
- `render-gtk`: `MarkdownBuffer::set_alignment`, calmer heading scale,
  semibold headings. `editor/mod.rs`: `apply_appearance` / `fit_column`.
- Icons recoloured: muted grey (rest) / near-white (hover, active), 1.65 stroke.

## Rendering + shortcuts pass (NOT compiled)

Source-only edits; first step is still `cargo build --workspace`.
- `aletheia-render-gtk/src/layout.rs` (new, GTK-free, unit-tested): column
  width fitting / drag maths.
- `buffer.rs`: tables are now a scrolled, full-width grid of wrapping labels
  with draggable column borders (drag on the overlay, double-click a handle to
  re-fit; widths remembered per session in `col_memory`). Rules (`---`, and the
  line under H1/H2) are `GtkSeparator`s sized to the visible width by a tick
  callback (`fit_hooks`). Code blocks use `paragraph_background` (full-width
  panel + language caption). Lists use per-depth hanging-indent tags instead of
  space indentation. Block gaps are a tiny empty paragraph (`al-gap`).
- `tags.rs` / `theme.rs` / `style.css`: spacing, quote panel, table + keycap CSS.
- `aletheia-ui/src/shortcuts.rs` + `settings.rs`: Settings is now a sidebar
  window (General / Keyboard shortcuts); `Ctrl+/` opens the shortcuts page.
  Keep `shortcuts::GROUPS` in sync when adding a shortcut.
- Things to eyeball first when it compiles: tab-after-bullet alignment
  (`•\t` with negative indent), `paragraph_background` on the bottom padding
  line of code blocks, and that table label heights wrap correctly inside the
  text-view anchor.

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
all-notes search (Ctrl+Shift+F, FTS5, titles+bodies) and current-note find (Ctrl+F), delete note (list menu + details
popover, with confirm), pin / favourite (header icons + list menu), move
note between notebooks (list menu), working tags (chips + popover in the
editor, TAGS section in the sidebar with filter and delete), clickable
links in preview, native table/image preview with drag resizing, Enter-continues-lists,
Ctrl+B/I/U/K, smart-toggle toolbar
with active-state highlighting, Indent/Outdent, sort modes, note previews,
empty states, welcome note on first launch (`PRAGMA user_version`),
Ctrl+E (read/edit), F11, and re-launch now presents the existing window.
Dead toolbar/header buttons were removed rather than left inert.

**Still open:** drag-and-drop reordering, notebook-level "new note here"
shortcut, light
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
  Tables and images use native GTK child widgets in the preview; image size
  is written back to Markdown as `{width=N}` when the resize grip is dragged.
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

- Markdown tables and supported HTML tables render as native GTK grids;
  images render as native GTK pictures anchored in the preview. Image bytes
  are loaded asynchronously through GIO (remote URI support depends on an
  installed GIO backend), and the drag grip persists image width in Markdown.
  The app references image files rather than copying them into the database.
- Raw HTML is intentionally a safe subset, not a browser engine. Supported
  elements include common inline formatting, anchors, images, paragraphs,
  headings, lists, blockquotes, preformatted code, semantic wrappers, and
  tables. Unsupported tags/attributes stay inert text; scripts, stylesheets,
  embedded frames, and event handlers are not executed.
- Thematic breaks (`---`) render as a line of `─` characters, not a drawn
  rule.
- Toolbar buttons do not yet consistently reflect cursor formatting state.
- Undo/redo covers source-buffer text edits; metadata actions such as
  deleting a notebook are not part of the text buffer's undo history.
- No drag-and-drop reordering in the sidebar or note list (the data model
  supports it — `Notebook::sort_order`, `Note::manual_order` — the UI
  doesn't expose it yet).
- The `app.new-note` GAction remains a stub; the actual creation logic is
  wired through the titlebar and note-list controls.
- Light theme and some advanced HTML semantics (for example, interactive
  `<details>` disclosure controls and complex table cell spans) are not
  implemented. Their contents remain visible where the parser supports the
  surrounding structure.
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
7. Then: cursor-context-aware toolbar highlighting,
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

## UI polish pass (NOT compiled)

- Font: Segoe UI (Light/Regular/Semibold/Bold) via `style.css` on
  `window, popover, tooltip, menu`; monospace widgets keep their own family.
- `style.rs`: the `gtk-xft-dpi` zoom + `al-ui` class hack is gone. Scaling is
  now two scoped providers (`apply_interface_scale` for top bar/panels 1-2,
  `apply_editor_scale` for panel 3) driven by the explicit
  `INTERFACE_SCALE_RULES` / `EDITOR_SCALE_RULES` tables. **When you add a
  `font-size` in `style.css`, add the selector to the matching table.**
  Absolute `size_points` tags in render-gtk (gap/code-block spacers) no
  longer follow Ctrl +/-.
- Per-panel accents (`accent_panel1..3` in `ui.conf`, default = `accent`),
  scoped CSS in `panel_accent_css`; settings window has the extra rows.
- CSS: shared eased transitions, accent focus rings, hairline borders,
  slim scrollbars, tooltip/menu shadows, compact note-row styling.
- Pane-width code intentionally untouched (widths are fixed).

### Icons + rendering (same pass, NOT compiled)
- New app logo: `aletheia-icons/assets/icons/svg/app-logo.svg` now embeds the
  512px master (crisp on HiDPI); hicolor PNG/SVG set + `.desktop` from the
  diverged branch added under `aletheia-app/data/`. `main.rs` registers the
  icon search path and `Window::set_default_icon_name`.
- New `ChevronUp` icon (svg + svg-accent + gresource xml + enum); find bar uses
  `IconButton`s instead of the ↑ ↓ × text glyphs.
- `style::tune_text_rendering`: greyscale AA, hintslight, dark preference.
- `style.css` bottom section "PREMIUM LAYER" (line-height, hairlines, gradients,
  focus glow, switch/scale styling); safe to delete as a unit.
