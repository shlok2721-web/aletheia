//! One open file: a `sourceview5` buffer + view, and the progressive loader.
//!
//! See `bigfile.rs` for the overall plan. This file is the GTK side of it:
//!
//! * small files (≤ 1 MiB) are read and shown synchronously;
//! * big files show their first ~160 KiB immediately; a background thread
//!   indexes the rest, the buffer is padded with one empty line per not-yet-
//!   loaded line (so line numbers and the scrollbar are right), and a 12 ms
//!   timer swaps real text in, **viewport first**. Jumping (Ctrl+G, `NN%`,
//!   dragging the scrollbar, a restored position) just changes what the
//!   viewport is, so the destination fills in on the very next ticks while the
//!   remaining chunks keep loading outward from there.
//! * the buffer is read-only (and undo is off) until every chunk is in, so the
//!   placeholders can never be edited or saved by accident.
//!
//! Syntax colours come from the generated GtkSourceView scheme
//! (`aletheia_render_gtk::scheme`), i.e. the same palette as the rendered view.
//!
//! **Privacy.** Select some text and right-click (or the Menu key) for
//! "Hide selected text" — see [`Doc::hide_selection`]. It stays fully
//! visible and editable, nothing is written to the file, but it's left out
//! of whatever `Ctrl+C` / the native "Copy" item puts on the clipboard,
//! letting you share a file that's mostly fine to share without also
//! handing over the few bits of it that aren't. It's remembered across a
//! close and reopen of the file (`session.rs`), which stores each hidden
//! span's own text alongside its offset so a file edited elsewhere between
//! sessions can't cause the wrong text to get hidden on reopen — the
//! session file is therefore as sensitive as the hidden text itself.
//!
//! **Markdown files** (`.md`, `.markdown`, …) additionally own a rendered
//! preview ([`Preview`], a `MarkdownBuffer`): the document's `widget` is a
//! small stack with an `edit` page (the coloured source view) and a `view`
//! page (the rendered Markdown). They open rendered, `Ctrl+E` flips between
//! the two, and the preview is re-rendered from the buffer whenever it is
//! shown after an edit. While a big file is still loading only the (read-only)
//! source is shown; the preview takes over once loading has finished.

use super::bigfile::{self, Chunk, ChunkIndex, ChunkState};
use crate::widgets::add_search_tags;
use aletheia_render_gtk::MarkdownBuffer;
use gio::prelude::*;
use gtk::prelude::*;
use sourceview5::prelude::*;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, BufReader, BufWriter, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::time::{Duration, Instant};

const TICK_MS: u64 = 12;
/// Time one timer tick may spend on placeholder inserts.
const PLACEHOLDER_BUDGET: Duration = Duration::from_millis(5);
/// Time one tick may spend swapping real text in (at least one chunk always is).
const APPLY_BUDGET: Duration = Duration::from_millis(8);
const MAX_IN_FLIGHT: usize = 2;

#[derive(Clone, Copy, Debug)]
pub enum DocEvent {
    Dirty(bool),
    Cursor,
    Progress,
    Finished,
    /// Rendered view <-> source switched (the find bar must re-target).
    Mode,
    /// A background Markdown render finished (find results can be refreshed).
    Rendered,
    /// A portion of text was hidden/unhidden (see [`Doc::hide_selection`]).
    /// The window should persist the session so it survives a restart.
    Hidden,
}

pub type DocHook = Rc<dyn Fn(&Path, DocEvent)>;

/// Where to go once the target region exists.
#[derive(Clone, Copy, Debug)]
pub enum Jump {
    /// 0-based lines: place the cursor on `cursor`, scroll `top` to the top
    /// (when both are equal the line is shown a quarter of the way down).
    Line { cursor: usize, top: usize },
    /// 0.0 = first line, 1.0 = last line.
    Fraction(f64),
}

enum Msg {
    Index(io::Result<Vec<Chunk>>),
    Chunk(usize, io::Result<Vec<u8>>),
}

struct Req {
    idx: usize,
    offset: u64,
    len: usize,
}

struct Loader {
    rx: Receiver<Msg>,
    req_tx: Sender<Req>,
    first: Chunk,
    index: ChunkIndex,
    have_index: bool,
    states: Vec<ChunkState>,
    /// Start-of-chunk marks (left gravity), one per chunk that has a
    /// placeholder (or real text) in the buffer. `marks[0]` is the buffer start.
    marks: Vec<gtk::TextMark>,
    ready: VecDeque<(usize, Vec<u8>)>,
    in_flight: usize,
    loaded: usize,
    last_reported: f64,
}

enum Step {
    Continue,
    Done,
    Fail(String),
    Gone,
}

/// Bytes processed per step of a streaming Replace All.
const REPLACE_BLOCK: usize = 8 * 1024 * 1024;

/// The pre-replace file, kept next to the original so Ctrl+Z / Ctrl+Shift+Z can
/// swap the two (a same-directory rename: instant, even for many GB).
struct DiskUndo {
    backup: PathBuf,
    /// `true` while the backup holds the *replaced* text (i.e. after an undo).
    undone: bool,
}

/// `/dir/.name.<tag>` next to `path` (same filesystem, so renames are atomic).
fn sibling(path: &Path, tag: &str) -> PathBuf {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    path.with_file_name(format!(".{name}.{tag}"))
}

/// Stream `src` into `dst` replacing every match, block by block (blocks end
/// right after a newline, so no match spans two blocks). Returns the number of
/// replacements. Runs on a worker thread; memory use is one block.
fn stream_replace(
    src: &Path,
    dst: &Path,
    matcher: &crate::search::Matcher,
    replacement: &str,
    progress: &AtomicU64,
) -> io::Result<usize> {
    let mut input = File::open(src)?;
    let mut out = BufWriter::with_capacity(1 << 20, File::create(dst)?);
    if let Ok(meta) = std::fs::metadata(src) {
        let _ = std::fs::set_permissions(dst, meta.permissions());
    }
    let mut block = vec![0u8; REPLACE_BLOCK];
    let mut carry: Vec<u8> = Vec::new();
    let mut total = 0usize;
    loop {
        let n = input.read(&mut block)?;
        let eof = n == 0;
        carry.extend_from_slice(&block[..n]);
        let cut = if eof {
            carry.len()
        } else {
            match carry.iter().rposition(|&b| b == b'\n') {
                Some(i) => i + 1,
                None => continue, // a line longer than the block: keep reading
            }
        };
        if cut > 0 {
            let text = std::str::from_utf8(&carry[..cut]).map_err(|_| {
                io::Error::new(io::ErrorKind::InvalidData, "the file is not valid UTF-8")
            })?;
            match matcher.replace_all(text, replacement) {
                Some((new, n)) => {
                    out.write_all(new.as_bytes())?;
                    total += n;
                }
                None => out.write_all(&carry[..cut])?,
            }
            carry.drain(..cut);
            progress.fetch_add(cut as u64, Ordering::Relaxed);
        }
        if eof {
            break;
        }
    }
    out.flush()?;
    Ok(total)
}

/// The rendered side of a Markdown document.
pub struct Preview {
    pub md: Rc<MarkdownBuffer>,
    pub view: gtk::TextView,
    pub scroller: gtk::ScrolledWindow,
    pub match_tag: gtk::TextTag,
    pub active_tag: gtk::TextTag,
}

/// Nothing but whitespace (checked only for tiny buffers).
fn is_blank(buffer: &gtk::TextBuffer) -> bool {
    let (start, end) = buffer.bounds();
    buffer.char_count() <= 256 && buffer.text(&start, &end, true).trim().is_empty()
}

/// `text` from its first line that has something on it; that line keeps its
/// indentation.
fn without_leading_blank_lines(text: &str) -> &str {
    let lead = text.len() - text.trim_start().len();
    match text[..lead].rfind('\n') {
        Some(newline) => &text[newline + 1..],
        None => text,
    }
}

/// `true` for file names that get the rendered Markdown view.
pub fn is_markdown_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| {
            matches!(
                e.to_ascii_lowercase().as_str(),
                "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdwn"
            )
        })
        .unwrap_or(false)
}

impl Preview {
    fn align(md: &MarkdownBuffer, ui: &crate::config::UiConfig) {
        md.set_alignment(
            ui.heading_align.justification(),
            ui.text_align.justification(),
        );
    }

    /// Apply the heading / text alignment of `ui` to the rendered view.
    pub fn apply_alignment(&self, ui: &crate::config::UiConfig) {
        Self::align(&self.md, ui);
    }

    fn new(path: &Path, hook: DocHook) -> Self {
        let md = Rc::new(MarkdownBuffer::new(crate::style::current_theme()));
        let (match_tag, active_tag) = add_search_tags(md.buffer(), "al-te-md-find");
        let view = gtk::TextView::builder()
            .buffer(md.buffer())
            .editable(false)
            .cursor_visible(false)
            .wrap_mode(gtk::WrapMode::WordChar)
            .top_margin(24)
            .bottom_margin(40)
            .left_margin(32)
            .right_margin(32)
            .pixels_below_lines(4)
            .css_classes(["al-editor-textview", "al-editor-preview"])
            .build();
        md.set_view(&view);
        // Same heading / text alignment as the notes reading view.
        Self::align(&md, &crate::config::UiConfig::load());
        let scroller = gtk::ScrolledWindow::builder()
            .child(&view)
            .hexpand(true)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Always)
            .overlay_scrolling(false)
            .css_classes(["al-textedit-scroller"])
            .build();

        {
            let (hook, path) = (hook, path.to_path_buf());
            md.connect_render_complete(move || hook(&path, DocEvent::Rendered));
        }

        // Links in the rendered view open in the default handler. Weak
        // references only: the controller lives on the view itself.
        let click = gtk::GestureClick::new();
        {
            let (weak_view, weak_md) = (view.downgrade(), Rc::downgrade(&md));
            click.connect_released(move |_, _, x, y| {
                let (Some(view), Some(md)) = (weak_view.upgrade(), weak_md.upgrade()) else {
                    return;
                };
                let (bx, by) =
                    view.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
                if let Some(iter) = view.iter_at_location(bx, by) {
                    if let Some(href) = md.href_at_iter(&iter) {
                        let _ = gio::AppInfo::launch_default_for_uri(
                            &href,
                            gio::AppLaunchContext::NONE,
                        );
                    }
                }
            });
        }
        view.add_controller(click);

        Self {
            md,
            view,
            scroller,
            match_tag,
            active_tag,
        }
    }
}

pub struct Doc {
    pub path: PathBuf,
    pub buffer: sourceview5::Buffer,
    pub view: sourceview5::View,
    #[allow(dead_code)]
    pub scroller: gtk::ScrolledWindow,
    /// What goes into the window's stack: the `edit` page (`scroller`) and,
    /// for Markdown, the `view` page (the rendered preview).
    pub widget: gtk::Stack,
    pub match_tag: gtk::TextTag,
    pub active_tag: gtk::TextTag,
    /// Marks text as hidden from the clipboard (see [`Doc::hide_selection`]).
    /// Purely an editor/session concept — never written to the file.
    hidden_tag: gtk::TextTag,
    /// `(start, end, text)` to re-apply `hidden_tag` to once the file has
    /// actually finished loading (see [`Doc::finish`]); set once at
    /// construction from the saved session and consumed there.
    pending_hidden: RefCell<Vec<(i32, i32, String)>>,
    preview: Option<Preview>,
    /// The user wants the rendered view (Markdown only).
    want_view: Cell<bool>,
    /// The rendered view is what is actually showing right now.
    viewing: Cell<bool>,
    /// Transient status text (replace progress / result).
    note: RefCell<Option<String>>,
    replacing: Cell<bool>,
    disk_undo: RefCell<Option<DiskUndo>>,
    /// The buffer changed since the preview was last rendered.
    preview_stale: Rc<Cell<bool>>,
    preview_rendered: Cell<bool>,
    hook: DocHook,
    suppress: Rc<Cell<bool>>,
    dirty: Rc<Cell<bool>>,
    loading: Cell<bool>,
    progress: Cell<f64>,
    /// Why this document can't be edited / saved (not UTF-8, read error, …).
    blocked: RefCell<Option<String>>,
    pending_jump: RefCell<Option<Jump>>,
    /// While set, the viewport is treated as being around this line (a jump
    /// scrolls asynchronously; this makes its chunk load without waiting).
    jump_focus: Cell<Option<(usize, u8)>>,
    /// Re-apply the jump's scroll once the chunk it landed in has real text.
    last_jump_top: Cell<Option<usize>>,
    restore: Cell<(usize, usize)>,
    loader: RefCell<Option<Loader>>,
}

impl Doc {
    pub fn new(
        path: &Path,
        scheme: Option<&sourceview5::StyleScheme>,
        restore: (usize, usize),
        hidden_ranges: Vec<(i32, i32, String)>,
        hook: DocHook,
    ) -> Rc<Self> {
        let buffer = sourceview5::Buffer::new(None::<&gtk::TextTagTable>);
        buffer.set_enable_undo(false);
        if let Some(lang) = sourceview5::LanguageManager::default().guess_language(Some(path), None)
        {
            buffer.set_language(Some(&lang));
        }
        if let Some(s) = scheme {
            buffer.set_style_scheme(Some(s));
        }
        buffer.set_highlight_syntax(true);
        buffer.set_highlight_matching_brackets(true);

        let view = sourceview5::View::with_buffer(&buffer);
        view.set_show_line_numbers(true);
        view.set_highlight_current_line(true);
        view.set_tab_width(4);
        view.set_auto_indent(true);
        view.set_monospace(true);
        view.set_smart_home_end(sourceview5::SmartHomeEndType::Before);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_top_margin(8);
        view.set_bottom_margin(32);
        view.set_left_margin(8);
        view.set_right_margin(16);
        view.set_editable(false);
        view.add_css_class("al-editor-textview");
        view.add_css_class("al-textedit-view");

        let scroller = gtk::ScrolledWindow::builder()
            .child(&view)
            .hexpand(true)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Always)
            .overlay_scrolling(false)
            .css_classes(["al-textedit-scroller"])
            .build();

        let (match_tag, active_tag) =
            add_search_tags(buffer.upcast_ref::<gtk::TextBuffer>(), "al-te-find");

        // A soft, distinct background so a hidden span still reads clearly
        // on screen — only copying it out is blocked, not looking at it.
        let hidden_tag = gtk::TextTag::builder()
            .name("al-te-hidden")
            .background("#4a2a35")
            .build();
        buffer.tag_table().add(&hidden_tag);

        let widget = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        widget.add_named(&scroller, Some("edit"));
        let preview = is_markdown_path(path).then(|| Preview::new(path, hook.clone()));
        if let Some(p) = &preview {
            widget.add_named(&p.scroller, Some("view"));
            // Double-click a table cell in the rendered view to edit it; the
            // change is written into this buffer (so Ctrl+S saves it). Same
            // engine and glue as the notes editor (`crate::tableedit`).
            let can_edit: Rc<dyn Fn() -> bool> = {
                let v = view.clone();
                Rc::new(move || v.is_editable())
            };
            let weak_md = Rc::downgrade(&p.md);
            let rerender: Rc<dyn Fn(&str)> = Rc::new(move |text: &str| {
                if let Some(md) = weak_md.upgrade() {
                    md.render(text);
                }
            });
            crate::tableedit::enable(
                &p.md,
                buffer.clone().upcast::<gtk::TextBuffer>(),
                can_edit,
                rerender,
            );
        }
        widget.set_visible_child_name("edit");

        let suppress = Rc::new(Cell::new(false));
        let dirty = Rc::new(Cell::new(false));
        let preview_stale = Rc::new(Cell::new(true));
        {
            let (suppress, dirty, hook, path, stale) = (
                suppress.clone(),
                dirty.clone(),
                hook.clone(),
                path.to_path_buf(),
                preview_stale.clone(),
            );
            buffer.connect_changed(move |_| {
                stale.set(true);
                if suppress.get() {
                    return;
                }
                if !dirty.replace(true) {
                    hook(&path, DocEvent::Dirty(true));
                }
            });
        }
        {
            let (hook, path) = (hook.clone(), path.to_path_buf());
            buffer.connect_cursor_position_notify(move |_| hook(&path, DocEvent::Cursor));
        }

        let doc = Rc::new(Self {
            path: path.to_path_buf(),
            buffer,
            view,
            scroller,
            widget,
            match_tag,
            active_tag,
            hidden_tag,
            pending_hidden: RefCell::new(hidden_ranges),
            want_view: Cell::new(preview.is_some()),
            preview,
            viewing: Cell::new(false),
            preview_stale,
            note: RefCell::new(None),
            replacing: Cell::new(false),
            disk_undo: RefCell::new(None),
            preview_rendered: Cell::new(false),
            hook,
            suppress,
            dirty,
            loading: Cell::new(false),
            progress: Cell::new(0.0),
            blocked: RefCell::new(None),
            pending_jump: RefCell::new(None),
            jump_focus: Cell::new(None),
            last_jump_top: Cell::new(None),
            restore: Cell::new(restore),
            loader: RefCell::new(None),
        });
        doc.wire_context_menu();
        doc.wire_clipboard_filter();
        doc.wire_blank_lines();
        doc
    }

    /// Keep stray blank lines off the top when copying and pasting.
    fn wire_blank_lines(&self) {
        // Pasting into a document that holds nothing but blank lines replaces
        // them: a "new" file often contains a newline, and clicking in it puts
        // the caret on line 2.
        self.view.connect_paste_clipboard(|view| {
            let buffer = view.buffer();
            if !view.is_editable() || !is_blank(&buffer) {
                return;
            }
            view.stop_signal_emission_by_name("paste-clipboard");
            let view = view.clone();
            view.clipboard()
                .read_text_async(gio::Cancellable::NONE, move |result| {
                    let Ok(Some(text)) = result else {
                        return;
                    };
                    let buffer = view.buffer();
                    if !view.is_editable() || !is_blank(&buffer) {
                        return;
                    }
                    let (mut start, mut end) = buffer.bounds();
                    buffer.begin_user_action();
                    buffer.delete(&mut start, &mut end);
                    buffer.insert(&mut start, without_leading_blank_lines(&text));
                    buffer.place_cursor(&start);
                    buffer.end_user_action();
                });
        });

        // The rendered view pads blocks with empty lines and zero-width
        // spaces; neither belongs in what gets copied out of it.
        if let Some(preview) = &self.preview {
            preview.view.connect_copy_clipboard(|view| {
                let buffer = view.buffer();
                let Some((start, end)) = buffer.selection_bounds() else {
                    return;
                };
                let text = buffer.text(&start, &end, false).replace('\u{200b}', "");
                let text = without_leading_blank_lines(&text);
                if !text.is_empty() {
                    view.clipboard().set_text(text);
                    view.stop_signal_emission_by_name("copy-clipboard");
                }
            });
        }
    }

    /// `Ctrl+C` and the view's native right-click "Copy" item both end up
    /// emitting this same `copy-clipboard` signal, so intercepting it here
    /// covers both: set the clipboard ourselves with any hidden spans left
    /// out, then stop the default handler so it doesn't overwrite that with
    /// the unfiltered selection. (Cut and paste are untouched — cutting is
    /// an explicit delete the user asked for, not a leak of the privacy
    /// feature, and paste never reads from inside this buffer at all.)
    fn wire_clipboard_filter(self: &Rc<Self>) {
        let weak = Rc::downgrade(self);
        self.view.connect_copy_clipboard(move |view| {
            let Some(doc) = weak.upgrade() else {
                return;
            };
            let Some(text) = doc.visible_selection_text() else {
                return;
            };
            if let Some(display) = gdk::Display::default() {
                display.clipboard().set_text(&text);
            }
            view.stop_signal_emission_by_name("copy-clipboard");
        });
    }

    /// Extra items merged into the source view's native right-click (and
    /// Menu-key) context menu, next to the built-in Cut/Copy/Paste/Undo/
    /// Redo — Markdown files get "Edit mode"/"Read mode" (on both the
    /// source and rendered views); every file gets the privacy toggle
    /// described on [`Doc::hide_selection`] (source view only: the rendered
    /// Markdown preview is a separate buffer this doesn't try to track).
    ///
    /// `GtkTextView` has no "about to show" hook for this native menu (GTK3's
    /// `populate-popup` is gone in GTK4), so the toggle's label and enabled
    /// state are instead kept in step with the current selection as it
    /// changes — well before a right-click can ever show the menu.
    fn wire_context_menu(self: &Rc<Self>) {
        let source_menu = gio::Menu::new();

        if let Some(preview) = &self.preview {
            let group = gio::SimpleActionGroup::new();

            let edit_action = gio::SimpleAction::new("edit-mode", None);
            {
                let weak = Rc::downgrade(self);
                edit_action.connect_activate(move |_, _| {
                    if let Some(doc) = weak.upgrade() {
                        doc.set_view_wanted(false);
                    }
                });
            }
            group.add_action(&edit_action);

            let read_action = gio::SimpleAction::new("read-mode", None);
            {
                let weak = Rc::downgrade(self);
                read_action.connect_activate(move |_, _| {
                    if let Some(doc) = weak.upgrade() {
                        doc.set_view_wanted(true);
                    }
                });
            }
            group.add_action(&read_action);

            let mode_section = gio::Menu::new();
            mode_section.append(Some("Edit mode"), Some("al-view-mode.edit-mode"));
            mode_section.append(Some("Read mode"), Some("al-view-mode.read-mode"));
            source_menu.append_section(None, &mode_section);

            let preview_menu = gio::Menu::new();
            preview_menu.append_section(None, &mode_section);

            self.view.insert_action_group("al-view-mode", Some(&group));
            preview
                .view
                .insert_action_group("al-view-mode", Some(&group));
            preview.view.set_extra_menu(Some(&preview_menu));
        }

        let privacy_group = gio::SimpleActionGroup::new();
        let toggle = gio::SimpleAction::new("toggle-hidden", None);
        toggle.set_enabled(false);
        {
            let weak = Rc::downgrade(self);
            toggle.connect_activate(move |_, _| {
                let Some(doc) = weak.upgrade() else {
                    return;
                };
                if doc.selection_is_hidden() {
                    doc.unhide_selection();
                } else {
                    doc.hide_selection();
                }
            });
        }
        privacy_group.add_action(&toggle);
        self.view
            .insert_action_group("al-privacy", Some(&privacy_group));

        let privacy_section = gio::Menu::new();
        privacy_section.append(Some("Hide selected text"), Some("al-privacy.toggle-hidden"));
        source_menu.append_section(None, &privacy_section);

        self.view.set_extra_menu(Some(&source_menu));

        {
            let weak = Rc::downgrade(self);
            self.buffer.connect_mark_set(move |_, _, mark| {
                if !matches!(mark.name().as_deref(), Some("insert" | "selection_bound")) {
                    return;
                }
                let Some(doc) = weak.upgrade() else {
                    return;
                };
                let hidden = doc.has_selection().then(|| doc.selection_is_hidden());
                toggle.set_enabled(hidden.is_some());
                let label = if hidden == Some(true) {
                    "Unhide selected text"
                } else {
                    "Hide selected text"
                };
                privacy_section.remove(0);
                privacy_section.insert(0, Some(label), Some("al-privacy.toggle-hidden"));
            });
        }
    }

    // --- queries ---------------------------------------------------------

    pub fn is_dirty(&self) -> bool {
        self.dirty.get()
    }

    pub fn is_loading(&self) -> bool {
        self.loading.get()
    }

    #[allow(dead_code)]
    pub fn progress(&self) -> f64 {
        self.progress.get()
    }

    pub fn blocked_reason(&self) -> Option<String> {
        self.blocked.borrow().clone()
    }

    // --- privacy: hide selected text from the clipboard -------------------
    //
    // This is an editor/session concept only: the tagged span stays exactly
    // as it is on disk (the file is never touched), it stays fully visible
    // (just picked out with a background colour) and fully editable — the
    // only thing that changes is that `Ctrl+C` / Copy leaves it out of what
    // lands on the clipboard. See [`TextEditorWindow`]'s `copy_filtered`
    // (`mod.rs`) for the clipboard side, and `session.rs` for how the
    // ranges survive closing and reopening the file.

    pub fn has_selection(&self) -> bool {
        self.buffer.has_selection()
    }

    /// Whether the *entire* current selection is already hidden (used to
    /// decide the context-menu item's label and what `toggle-hidden` does).
    /// `false` when there is no selection.
    pub fn selection_is_hidden(&self) -> bool {
        let Some((start, end)) = self.buffer.selection_bounds() else {
            return false;
        };
        if start == end || !start.has_tag(&self.hidden_tag) {
            return false;
        }
        let mut iter = start;
        // The selection is fully hidden iff the tag doesn't toggle off
        // before `end` — cheap even for a huge selection, since this only
        // visits actual tag boundaries rather than every character.
        !iter.forward_to_tag_toggle(Some(&self.hidden_tag)) || iter >= end
    }

    /// Mark the current selection hidden from the clipboard. A no-op
    /// without a selection.
    pub fn hide_selection(&self) {
        let Some((start, end)) = self.buffer.selection_bounds() else {
            return;
        };
        self.buffer.apply_tag(&self.hidden_tag, &start, &end);
        (self.hook)(&self.path, DocEvent::Hidden);
    }

    /// Reveal the current selection to the clipboard again. A no-op without
    /// a selection.
    pub fn unhide_selection(&self) {
        let Some((start, end)) = self.buffer.selection_bounds() else {
            return;
        };
        self.buffer.remove_tag(&self.hidden_tag, &start, &end);
        (self.hook)(&self.path, DocEvent::Hidden);
    }

    /// `(start, end, text)` for each span currently marked hidden, in
    /// buffer order — what `session.rs` persists so hiding survives closing
    /// and reopening the file, and so a reopen can tell whether the file
    /// changed elsewhere in the meantime (see [`Doc::apply_pending_hidden`]).
    pub fn hidden_ranges(&self) -> Vec<(i32, i32, String)> {
        let text_buffer = self.buffer.upcast_ref::<gtk::TextBuffer>();
        let mut out = Vec::new();
        let mut iter = self.buffer.start_iter();
        let mut open: Option<gtk::TextIter> = iter.has_tag(&self.hidden_tag).then_some(iter);
        while iter.forward_to_tag_toggle(Some(&self.hidden_tag)) {
            match open.take() {
                Some(start) => {
                    let text = text_buffer.text(&start, &iter, true);
                    out.push((start.offset(), iter.offset(), text.to_string()));
                }
                None => open = Some(iter),
            }
        }
        if let Some(start) = open {
            let end = self.buffer.end_iter();
            let text = text_buffer.text(&start, &end, true);
            out.push((start.offset(), end.offset(), text.to_string()));
        }
        out
    }

    /// Text of the buffer's current selection with any hidden spans
    /// removed — what actually goes on the clipboard. `None` without a
    /// selection.
    pub fn visible_selection_text(&self) -> Option<String> {
        let (start, end) = self.buffer.selection_bounds()?;
        let mut out = String::new();
        let mut pos = start;
        while pos < end {
            let hidden_here = pos.has_tag(&self.hidden_tag);
            let mut next = pos;
            if !next.forward_to_tag_toggle(Some(&self.hidden_tag)) || next > end {
                next = end;
            }
            if !hidden_here {
                out.push_str(
                    self.buffer
                        .upcast_ref::<gtk::TextBuffer>()
                        .text(&pos, &next, true)
                        .as_str(),
                );
            }
            pos = next;
        }
        Some(out)
    }

    /// Re-apply the hidden ranges carried over from the saved session, once
    /// the file has actually finished loading (see [`Doc::finish`] — for a
    /// big file loading progressively, applying them any earlier would mean
    /// tagging placeholder text that's about to be replaced).
    ///
    /// A saved offset is only ever a *claim* about where the hidden text
    /// was last time. If the file was edited elsewhere since then, that
    /// offset may now land on something else entirely — re-hiding it there
    /// would hide text the user never marked, which is worse than not
    /// re-hiding it at all. So the text actually at that offset now is
    /// compared against the text that was saved, and the hide is skipped
    /// (not guessed at elsewhere) when they don't match.
    fn apply_pending_hidden(&self) {
        let ranges = self.pending_hidden.take();
        if ranges.is_empty() {
            return;
        }
        let text_buffer = self.buffer.upcast_ref::<gtk::TextBuffer>();
        let len = self.buffer.char_count();
        for (start, end, want) in ranges {
            if start < 0 || end > len || start >= end {
                continue;
            }
            let start = self.buffer.iter_at_offset(start);
            let end = self.buffer.iter_at_offset(end);
            if text_buffer.text(&start, &end, true).as_str() != want.as_str() {
                continue;
            }
            self.buffer.apply_tag(&self.hidden_tag, &start, &end);
        }
    }

    pub fn language_name(&self) -> String {
        if self.viewing.get() {
            return "Markdown · rendered".to_string();
        }
        self.buffer
            .language()
            .map(|l| l.name().to_string())
            .unwrap_or_else(|| "Plain text".to_string())
    }

    /// 0-based line of the caret.
    pub fn cursor_line(&self) -> usize {
        self.buffer
            .iter_at_mark(&self.buffer.get_insert())
            .line()
            .max(0) as usize
    }

    /// 1-based `(line, visual column)` for the status bar.
    pub fn cursor_pos(&self) -> (usize, usize) {
        let it = self.buffer.iter_at_mark(&self.buffer.get_insert());
        (
            it.line().max(0) as usize + 1,
            self.view.visual_column(&it) as usize + 1,
        )
    }

    pub fn total_lines(&self) -> usize {
        self.buffer.line_count().max(1) as usize
    }

    /// 0-based first visible line, or the restored one if the view isn't
    /// laid out yet (so closing a never-shown tab keeps its position).
    pub fn top_line(&self) -> usize {
        let rect = self.view.visible_rect();
        if rect.height() <= 1 {
            return self.restore.get().1;
        }
        self.view
            .iter_at_location(rect.x(), rect.y())
            .map(|i| i.line().max(0) as usize)
            .unwrap_or(0)
    }

    /// `(cursor line, top line)` to persist. A document that was never laid
    /// out (restored tab nobody looked at) or whose jump is still pending
    /// keeps the position it was restored with.
    pub fn saved_position(&self) -> (usize, usize) {
        if self.pending_jump.borrow().is_some() || self.view.visible_rect().height() <= 1 {
            self.restore.get()
        } else {
            (self.cursor_line(), self.top_line())
        }
    }

    pub fn status_text(&self) -> Option<String> {
        if let Some(b) = self.blocked.borrow().as_ref() {
            return Some(b.clone());
        }
        let note = self.note.borrow().clone();
        if self.loading.get() {
            let pct = (self.progress.get() * 100.0).floor() as u32;
            let base = format!("Loading {pct}% · read-only until loaded");
            return Some(match note {
                Some(n) => format!("{n}  ·  {base}"),
                None => base,
            });
        }
        if let Some(n) = note {
            return Some(n);
        }
        if self.preview.is_some() {
            return Some(if self.viewing.get() {
                "Viewing · Ctrl+E to edit".to_string()
            } else {
                "Editing · Ctrl+E (or Esc) for the rendered view".to_string()
            });
        }
        None
    }

    pub fn focus(&self) {
        match (&self.preview, self.viewing.get()) {
            (Some(p), true) => {
                p.view.grab_focus();
            }
            _ => {
                self.view.grab_focus();
            }
        }
    }

    // --- markdown: rendered view <-> source ---------------------------------

    pub fn is_markdown(&self) -> bool {
        self.preview.is_some()
    }

    /// The rendered view is showing (as opposed to the source).
    pub fn is_viewing(&self) -> bool {
        self.viewing.get()
    }

    /// The user's choice (kept even while a big file is still loading).
    pub fn wants_view(&self) -> bool {
        self.want_view.get()
    }

    pub fn preview(&self) -> Option<&Preview> {
        self.preview.as_ref()
    }

    /// Choose the rendered view (`true`) or the source (`false`). Takes
    /// effect at once, or as soon as loading has finished.
    pub fn set_view_wanted(&self, want_view: bool) {
        if self.preview.is_none() {
            return;
        }
        self.want_view.set(want_view);
        self.apply_mode();
    }

    pub fn toggle_mode(&self) {
        self.set_view_wanted(!self.want_view.get());
    }

    /// Scroll the rendered view to its very top / bottom (Home / End).
    pub fn jump_to_edge(&self, to_end: bool) {
        if let Some(p) = &self.preview {
            let adj = p.scroller.vadjustment();
            if to_end {
                adj.set_value(adj.upper() - adj.page_size());
            } else {
                adj.set_value(adj.lower());
            }
        }
    }

    /// Where the source is scrolled to, as a fraction of the document.
    fn top_fraction(&self) -> Option<f64> {
        let top = self.top_line();
        if top == 0 {
            return None;
        }
        Some((top as f64 / self.total_lines() as f64).clamp(0.0, 1.0))
    }

    fn apply_mode(&self) {
        let Some(p) = &self.preview else {
            return;
        };
        let show_view = self.want_view.get() && !self.loading.get();
        let was_viewing = self.viewing.get();
        if show_view {
            if self.preview_stale.replace(false) {
                let text =
                    self.buffer
                        .text(&self.buffer.start_iter(), &self.buffer.end_iter(), false);
                let frac = self.top_fraction();
                if self.preview_rendered.replace(true) {
                    p.md.render_at(&text, frac);
                } else {
                    p.md.render_new(&text, frac);
                }
            }
            self.widget.set_visible_child_name("view");
        } else {
            self.widget.set_visible_child_name("edit");
            // Leaving the rendered view: put the source where the reader was.
            if was_viewing {
                let adj = p.scroller.vadjustment();
                if adj.page_size() > 1.0 && adj.value() > 1.0 {
                    let frac = (adj.value() / adj.upper().max(1.0)).clamp(0.0, 1.0);
                    let line = (self.total_lines() as f64 * frac) as usize;
                    self.apply_jump(line, line);
                }
            }
        }
        self.viewing.set(show_view);
        (self.hook)(&self.path, DocEvent::Mode);
    }

    // --- loading ---------------------------------------------------------

    /// Read the file. Call once, when the tab is first shown.
    pub fn load(self: &Rc<Self>) {
        let size = match std::fs::metadata(&self.path) {
            Ok(m) => m.len(),
            // A path that doesn't exist yet is a new, empty file: it is
            // created by the first save.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // A brand-new file: nothing to render, start typing.
                self.want_view.set(false);
                self.set_initial_text(b"");
                self.finish();
                return;
            }
            Err(e) => return self.fail(format!("Could not open {}: {e}", self.path.display())),
        };
        if size > bigfile::HIGHLIGHT_MAX_BYTES {
            self.buffer.set_highlight_syntax(false);
            self.buffer.set_highlight_matching_brackets(false);
        }

        if size <= bigfile::SMALL_FILE_BYTES {
            match std::fs::read(&self.path) {
                Ok(bytes) => {
                    self.set_initial_text(&bytes);
                    self.finish();
                    let (c, t) = self.restore.get();
                    if (c, t) != (0, 0) {
                        self.apply_jump(c, t);
                    }
                }
                Err(e) => self.fail(format!("Could not read {}: {e}", self.path.display())),
            }
            return;
        }

        let file = match File::open(&self.path) {
            Ok(f) => f,
            Err(e) => return self.fail(format!("Could not open {}: {e}", self.path.display())),
        };
        let mut reader = BufReader::new(file);
        let (first, eof) = match bigfile::read_first_chunk(&mut reader, bigfile::FIRST_CHUNK_BYTES)
        {
            Ok(r) => r,
            Err(e) => return self.fail(format!("Could not read {}: {e}", self.path.display())),
        };
        self.loading.set(true);
        self.view.set_editable(false);
        self.set_initial_text(&first);
        if eof {
            self.finish();
            return;
        }
        drop(reader);

        let first_chunk = Chunk {
            offset: 0,
            len: first.len(),
            first_line: 0,
            newlines: bigfile::count_newlines(&first),
        };

        // Background threads: one scans the rest of the file into a chunk
        // index, one serves chunk-read requests.
        let (tx, rx) = mpsc::channel::<Msg>();
        let (req_tx, req_rx) = mpsc::channel::<Req>();
        {
            let tx = tx.clone();
            let path = self.path.clone();
            std::thread::spawn(move || {
                let res = File::open(&path).and_then(|mut f| {
                    f.seek(SeekFrom::Start(first_chunk.len as u64))?;
                    bigfile::build_index(
                        f,
                        first_chunk.len as u64,
                        first_chunk.newlines,
                        bigfile::CHUNK_BYTES,
                    )
                });
                let _ = tx.send(Msg::Index(res));
            });
        }
        {
            let path = self.path.clone();
            std::thread::spawn(move || {
                let mut file = File::open(&path);
                while let Ok(req) = req_rx.recv() {
                    let res = match file.as_mut() {
                        Ok(f) => read_at(f, req.offset, req.len),
                        Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
                    };
                    if tx.send(Msg::Chunk(req.idx, res)).is_err() {
                        break;
                    }
                }
            });
        }

        let start_mark = self
            .buffer
            .create_mark(None, &self.buffer.start_iter(), true);
        *self.loader.borrow_mut() = Some(Loader {
            rx,
            req_tx,
            first: first_chunk,
            index: ChunkIndex::default(),
            have_index: false,
            states: Vec::new(),
            marks: vec![start_mark],
            ready: VecDeque::new(),
            in_flight: 0,
            loaded: 1,
            last_reported: 0.0,
        });
        let (c, t) = self.restore.get();
        if (c, t) != (0, 0) {
            *self.pending_jump.borrow_mut() = Some(Jump::Line { cursor: c, top: t });
        }
        (self.hook)(&self.path, DocEvent::Progress);

        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(TICK_MS), move || {
            match weak.upgrade() {
                Some(doc) => doc.tick(),
                None => glib::ControlFlow::Break,
            }
        });
    }

    fn set_initial_text(&self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        if matches!(text, Cow::Owned(_)) {
            self.mark_lossy();
        }
        self.suppress.set(true);
        self.buffer.set_text(&text);
        self.suppress.set(false);
        self.buffer.place_cursor(&self.buffer.start_iter());
    }

    fn mark_lossy(&self) {
        let mut b = self.blocked.borrow_mut();
        if b.is_none() {
            *b = Some("Not valid UTF-8 — opened read-only (saving is disabled)".into());
        }
    }

    fn finish(&self) {
        *self.loader.borrow_mut() = None;
        self.loading.set(false);
        self.progress.set(1.0);
        self.jump_focus.set(None);
        self.last_jump_top.set(None);
        self.buffer.set_enable_undo(true);
        self.view.set_editable(self.blocked.borrow().is_none());
        // A jump that was still waiting can be applied for real now.
        if let Some(j) = self.pending_jump.borrow_mut().take() {
            let total = self.total_lines();
            let (c, t) = jump_lines(j, total);
            self.apply_jump(c, t);
        }
        self.apply_mode();
        self.apply_pending_hidden();
        (self.hook)(&self.path, DocEvent::Progress);
        (self.hook)(&self.path, DocEvent::Finished);
    }

    fn fail(&self, msg: String) {
        log::warn!("{msg}");
        *self.loader.borrow_mut() = None;
        self.loading.set(false);
        self.progress.set(1.0);
        *self.blocked.borrow_mut() = Some(msg);
        self.view.set_editable(false);
        // Nothing worth rendering: show the (empty, read-only) source.
        self.want_view.set(false);
        self.apply_mode();
        self.apply_pending_hidden();
        (self.hook)(&self.path, DocEvent::Progress);
        (self.hook)(&self.path, DocEvent::Finished);
    }

    fn tick(self: &Rc<Self>) -> glib::ControlFlow {
        match self.step() {
            Step::Continue => glib::ControlFlow::Continue,
            Step::Gone => glib::ControlFlow::Break,
            Step::Done => {
                self.finish();
                glib::ControlFlow::Break
            }
            Step::Fail(m) => {
                self.fail(m);
                glib::ControlFlow::Break
            }
        }
    }

    fn step(&self) -> Step {
        let mut guard = self.loader.borrow_mut();
        let Some(l) = guard.as_mut() else {
            return Step::Gone;
        };
        let started = Instant::now();

        // 1. messages from the worker threads. An empty queue is normal;
        //    a disconnected channel means every worker has exited, so waiting
        //    for another tick would leave this document loading forever.
        let mut messages = Vec::new();
        if drain_available(&l.rx, &mut messages).is_err() {
            return Step::Fail(format!(
                "The background file loader stopped unexpectedly for {}",
                self.path.display()
            ));
        }
        for msg in messages {
            match msg {
                Msg::Index(Ok(rest)) => {
                    let mut all = Vec::with_capacity(rest.len() + 1);
                    all.push(l.first);
                    all.extend(rest);
                    l.states = vec![ChunkState::Pending; all.len()];
                    l.states[0] = ChunkState::Loaded;
                    l.loaded = 1;
                    l.index = ChunkIndex::new(all);
                    l.have_index = true;
                }
                Msg::Index(Err(e)) => {
                    return Step::Fail(format!("Could not index {}: {e}", self.path.display()))
                }
                Msg::Chunk(idx, Ok(data)) => {
                    l.in_flight = l.in_flight.saturating_sub(1);
                    l.ready.push_back((idx, data));
                }
                Msg::Chunk(_, Err(e)) => {
                    return Step::Fail(format!(
                        "Could not read {} (changed on disk?): {e}",
                        self.path.display()
                    ))
                }
            }
        }

        // 2. placeholders: one empty line per line of every unloaded chunk
        if l.have_index {
            self.suppress.set(true);
            while l.marks.len() < l.index.len() && started.elapsed() < PLACEHOLDER_BUDGET {
                let Some(c) = l.index.get(l.marks.len()) else {
                    break;
                };
                let mut end = self.buffer.end_iter();
                let mark = self.buffer.create_mark(None, &end, true);
                l.marks.push(mark);
                if c.newlines > 0 {
                    self.buffer.insert(&mut end, &"\n".repeat(c.newlines));
                }
            }
            self.suppress.set(false);
        }

        // 3. a pending jump, as soon as its destination has a placeholder
        self.resolve_pending_jump(l);

        // 4. swap real text in (the one that is on screen was asked for first)
        let apply_started = Instant::now();
        while let Some((idx, data)) = l.ready.pop_front() {
            self.replace_chunk(l, idx, &data);
            if apply_started.elapsed() >= APPLY_BUDGET {
                break;
            }
        }

        // 5. ask for more: visible chunks first, then outward
        if l.have_index {
            let (lo, hi) = self.visible_chunks(&l.index);
            while l.in_flight < MAX_IN_FLIGHT {
                let Some(i) = bigfile::pick_next(&l.states, lo, hi, l.marks.len()) else {
                    break;
                };
                let Some(c) = l.index.get(i) else { break };
                l.states[i] = ChunkState::Requested;
                if l.req_tx
                    .send(Req {
                        idx: i,
                        offset: c.offset,
                        len: c.len,
                    })
                    .is_err()
                {
                    return Step::Fail("The file reader stopped unexpectedly".into());
                }
                l.in_flight += 1;
            }
        }

        // 6. progress / completion
        if l.have_index {
            let frac = l.loaded as f64 / l.index.len().max(1) as f64;
            self.progress.set(frac);
            if frac - l.last_reported >= 0.01 {
                l.last_reported = frac;
                (self.hook)(&self.path, DocEvent::Progress);
            }
            if l.loaded >= l.index.len() {
                return Step::Done;
            }
        }
        Step::Continue
    }

    fn replace_chunk(&self, l: &mut Loader, idx: usize, data: &[u8]) {
        let (Some(c), true) = (l.index.get(idx), idx < l.marks.len()) else {
            return;
        };
        let text = String::from_utf8_lossy(data);
        if matches!(text, Cow::Owned(_)) {
            self.mark_lossy();
        }
        let buf = &self.buffer;
        let start = buf.iter_at_mark(&l.marks[idx]);
        let end = if idx + 1 < l.marks.len() {
            buf.iter_at_mark(&l.marks[idx + 1])
        } else {
            buf.end_iter()
        };
        let (s_off, e_off) = (start.offset(), end.offset());
        let cursor = buf.cursor_position();

        self.suppress.set(true);
        let (mut s, mut e) = (start, end);
        buf.delete(&mut s, &mut e);
        let mut at = buf.iter_at_mark(&l.marks[idx]);
        buf.insert(&mut at, &text);
        // Both marks sat at the same spot after the delete; the next chunk's
        // start must end up *after* the new text.
        if idx + 1 < l.marks.len() {
            buf.move_mark(&l.marks[idx + 1], &at);
        }
        // A caret that was inside the placeholder block stays on the same line.
        if cursor >= s_off && cursor < e_off {
            let k = ((cursor - s_off) as usize).min(c.newlines);
            if let Some(it) = buf.iter_at_line((c.first_line + k) as i32) {
                buf.place_cursor(&it);
            }
        }
        self.suppress.set(false);

        if l.states[idx] != ChunkState::Loaded {
            l.states[idx] = ChunkState::Loaded;
            l.loaded += 1;
        }
        // The jump target now has its real height: scroll to it once more.
        if let Some(top) = self.last_jump_top.get() {
            if l.index.chunk_for_line(top) == idx {
                self.last_jump_top.set(None);
                self.scroll_top_to(top, false);
            }
        }
    }

    fn visible_chunks(&self, index: &ChunkIndex) -> (usize, usize) {
        if let Some((line, ticks)) = self.jump_focus.get() {
            self.jump_focus.set(if ticks > 1 {
                Some((line, ticks - 1))
            } else {
                None
            });
            let c = index.chunk_for_line(line);
            return (c, c);
        }
        let rect = self.view.visible_rect();
        let line_at = |y: i32| {
            self.view
                .iter_at_location(rect.x(), y)
                .map(|i| i.line().max(0) as usize)
        };
        let top = line_at(rect.y()).unwrap_or(0);
        let bottom = line_at(rect.y() + rect.height()).unwrap_or(top);
        (
            index.chunk_for_line(top),
            index.chunk_for_line(bottom.max(top)),
        )
    }

    // --- jumping ---------------------------------------------------------

    /// Go to a line / fraction. While the file is still loading the jump is
    /// queued until its destination has a placeholder (normally a few ms), and
    /// that destination is then loaded first.
    pub fn goto(&self, jump: Jump) {
        if self.loading.get() {
            *self.pending_jump.borrow_mut() = Some(jump);
        } else {
            let (c, t) = jump_lines(jump, self.total_lines());
            self.apply_jump(c, t);
        }
    }

    fn resolve_pending_jump(&self, l: &Loader) {
        let Some(j) = *self.pending_jump.borrow() else {
            return;
        };
        let (cursor, top) = if l.have_index {
            jump_lines(j, l.index.total_lines())
        } else {
            match j {
                Jump::Line { cursor, top } if cursor.max(top) < l.first.newlines => (cursor, top),
                _ => return,
            }
        };
        let need = cursor.max(top);
        if l.have_index && l.index.chunk_for_line(need) >= l.marks.len() {
            // Destination has no placeholder yet; remember the resolved lines.
            *self.pending_jump.borrow_mut() = Some(Jump::Line { cursor, top });
            return;
        }
        *self.pending_jump.borrow_mut() = None;
        self.jump_focus.set(Some((need, 20)));
        self.apply_jump(cursor, top);
    }

    fn apply_jump(&self, cursor: usize, top: usize) {
        let buf = &self.buffer;
        let last = (buf.line_count() - 1).max(0);
        let (c, t) = ((cursor as i32).min(last), (top as i32).min(last));
        if let Some(it) = buf.iter_at_line(c) {
            buf.place_cursor(&it);
        }
        self.scroll_top_to(t as usize, c == t);
        if self.loading.get() {
            self.last_jump_top.set(Some(t as usize));
        }
    }

    fn scroll_top_to(&self, line: usize, comfortable: bool) {
        if let Some(mut it) = self.buffer.iter_at_line(line as i32) {
            let yalign = if comfortable { 0.25 } else { 0.0 };
            self.view.scroll_to_iter(&mut it, 0.0, true, 0.0, yalign);
        }
    }

    // --- saving ----------------------------------------------------------

    pub fn save(&self) -> Result<(), String> {
        if let Some(b) = self.blocked.borrow().as_ref() {
            return Err(b.clone());
        }
        if self.loading.get() {
            return Err("The file is still loading".into());
        }
        let text = self
            .buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), false);
        std::fs::write(&self.path, text.as_str())
            .map_err(|e| format!("Could not save {}: {e}", self.path.display()))?;
        // The file now holds edits the backup doesn't know about.
        self.discard_disk_undo();
        if self.dirty.replace(false) {
            (self.hook)(&self.path, DocEvent::Dirty(false));
        }
        Ok(())
    }

    // --- whole-file Replace All for files that are still loading -------------

    fn set_note(&self, note: Option<String>) {
        *self.note.borrow_mut() = note;
        (self.hook)(&self.path, DocEvent::Progress);
    }

    /// Show `msg` for a few seconds.
    fn flash(self: &Rc<Self>, msg: String) {
        self.set_note(Some(msg.clone()));
        let weak = Rc::downgrade(self);
        glib::timeout_add_seconds_local_once(8, move || {
            if let Some(doc) = weak.upgrade() {
                if doc.note.borrow().as_deref() == Some(msg.as_str()) {
                    doc.set_note(None);
                }
            }
        });
    }

    /// Replace All for a big file that is not fully in the buffer: stream the
    /// *file* through the matcher on a worker thread, swap the result in
    /// (keeping the original as a hidden sibling for Ctrl+Z) and reload.
    pub fn replace_all_on_disk(
        self: &Rc<Self>,
        query: String,
        opts: crate::search::SearchOptions,
        replacement: String,
    ) {
        if self.replacing.get() {
            return;
        }
        if let Some(b) = self.blocked.borrow().clone() {
            self.flash(b);
            return;
        }
        let matcher = match crate::search::Matcher::new(&query, &opts) {
            Ok(m) => m,
            Err(e) => {
                self.flash(format!("Invalid pattern: {e}"));
                return;
            }
        };
        self.replacing.set(true);
        let path = self.path.clone();
        let tmp = sibling(&path, "aletheia-replace");
        let total = std::fs::metadata(&path)
            .map(|m| m.len())
            .unwrap_or(0)
            .max(1);
        let progress = Arc::new(AtomicU64::new(0));
        let (tx, rx) = mpsc::channel::<io::Result<usize>>();
        {
            let (path, tmp, progress) = (path, tmp.clone(), progress.clone());
            std::thread::spawn(move || {
                let res = stream_replace(&path, &tmp, &matcher, &replacement, &progress);
                if !matches!(res, Ok(n) if n > 0) {
                    let _ = std::fs::remove_file(&tmp);
                }
                let _ = tx.send(res);
            });
        }
        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(100), move || {
            let Some(doc) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            match rx.try_recv() {
                Ok(res) => {
                    doc.finish_disk_replace(res, &tmp);
                    glib::ControlFlow::Break
                }
                Err(TryRecvError::Empty) => {
                    let pct = progress.load(Ordering::Relaxed) * 100 / total;
                    doc.set_note(Some(format!("Replacing on disk… {pct}%")));
                    glib::ControlFlow::Continue
                }
                Err(TryRecvError::Disconnected) => {
                    doc.replacing.set(false);
                    doc.flash("Replace stopped unexpectedly".into());
                    glib::ControlFlow::Break
                }
            }
        });
    }

    fn finish_disk_replace(self: &Rc<Self>, res: io::Result<usize>, tmp: &Path) {
        self.replacing.set(false);
        match res {
            Err(e) => self.flash(format!("Replace failed: {e}")),
            Ok(0) => self.flash("No matches in the file".into()),
            Ok(_) if self.dirty.get() => {
                // The file finished loading and was edited while we were
                // streaming: swapping the disk file would drop those edits.
                let _ = std::fs::remove_file(tmp);
                self.flash("Edited while replacing: save or undo your edits, then retry".into());
            }
            Ok(n) => {
                let backup = sibling(&self.path, "aletheia-undo");
                if let Err(e) = std::fs::rename(&self.path, &backup) {
                    let _ = std::fs::remove_file(tmp);
                    self.flash(format!("Could not replace: {e}"));
                    return;
                }
                if let Err(e) = std::fs::rename(tmp, &self.path) {
                    let _ = std::fs::rename(&backup, &self.path);
                    self.flash(format!("Could not replace: {e}"));
                    return;
                }
                *self.disk_undo.borrow_mut() = Some(DiskUndo {
                    backup,
                    undone: false,
                });
                self.flash(format!(
                    "Replaced {n} match{} · Ctrl+Z undoes",
                    if n == 1 { "" } else { "es" }
                ));
                self.reload();
            }
        }
    }

    /// Ctrl+Z (`redo == false`) / Ctrl+Shift+Z (`true`) should be handled by
    /// [`disk_swap`](Self::disk_swap): the whole-file replace is the next
    /// thing to undo/redo (the buffer's own undo history is empty/exhausted).
    pub fn disk_undo_ready(&self, redo: bool) -> bool {
        if self.replacing.get() {
            return false;
        }
        match self.disk_undo.borrow().as_ref() {
            Some(u) if redo => u.undone && !self.buffer.can_redo(),
            Some(u) => !u.undone && !self.buffer.can_undo(),
            None => false,
        }
    }

    /// Swap the file with its backup (undo <-> redo of a whole-file replace)
    /// and reload the view from it.
    pub fn disk_swap(self: &Rc<Self>) {
        let Some((backup, undone)) = self
            .disk_undo
            .borrow()
            .as_ref()
            .map(|u| (u.backup.clone(), u.undone))
        else {
            return;
        };
        let swap = sibling(&self.path, "aletheia-swap");
        let moved = std::fs::rename(&self.path, &swap).and_then(|_| {
            std::fs::rename(&backup, &self.path).inspect_err(|_e| {
                let _ = std::fs::rename(&swap, &self.path);
            })
        });
        if let Err(e) = moved {
            self.flash(format!("Could not undo: {e}"));
            return;
        }
        if let Err(e) = std::fs::rename(&swap, &backup) {
            log::warn!("could not finish swap for {}: {e}", self.path.display());
        }
        if let Some(u) = self.disk_undo.borrow_mut().as_mut() {
            u.undone = !undone;
        }
        self.flash(
            if undone {
                "Redone · Ctrl+Z undoes"
            } else {
                "Undone · Ctrl+Shift+Z redoes"
            }
            .into(),
        );
        self.reload();
    }

    /// Forget the backup (file saved with edits, tab closed, app closing).
    pub fn discard_disk_undo(&self) {
        if let Some(u) = self.disk_undo.borrow_mut().take() {
            let _ = std::fs::remove_file(&u.backup);
        }
    }

    /// Throw away the buffer and load the file again from disk, keeping the
    /// reader's place. Used after the file was rewritten on disk.
    fn reload(self: &Rc<Self>) {
        self.restore.set(self.saved_position());
        self.suppress.set(true);
        // Turning undo off also clears the history: the new text is the
        // baseline (whole-file undo is the backup's job).
        self.buffer.set_enable_undo(false);
        self.buffer.set_text("");
        self.suppress.set(false);
        *self.loader.borrow_mut() = None;
        *self.pending_jump.borrow_mut() = None;
        self.jump_focus.set(None);
        self.last_jump_top.set(None);
        self.loading.set(false);
        self.preview_stale.set(true);
        if self.dirty.replace(false) {
            (self.hook)(&self.path, DocEvent::Dirty(false));
        }
        self.load();
    }
}

impl Drop for Doc {
    fn drop(&mut self) {
        self.discard_disk_undo();
    }
}

fn jump_lines(j: Jump, total_lines: usize) -> (usize, usize) {
    match j {
        Jump::Line { cursor, top } => (cursor, top),
        Jump::Fraction(f) => {
            let line =
                ((total_lines.saturating_sub(1)) as f64 * f.clamp(0.0, 1.0)).round() as usize;
            (line, line)
        }
    }
}

/// Move all currently queued worker messages into `out`.
///
/// `Empty` means the workers are still connected and may send more later;
/// `Disconnected` means there will never be another message and the caller
/// must stop waiting for progress.
fn drain_available<T>(rx: &Receiver<T>, out: &mut Vec<T>) -> Result<(), TryRecvError> {
    loop {
        match rx.try_recv() {
            Ok(message) => out.push(message),
            Err(TryRecvError::Empty) => return Ok(()),
            Err(TryRecvError::Disconnected) => return Err(TryRecvError::Disconnected),
        }
    }
}

fn read_at(f: &mut File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf)?;
    Ok(buf)
}

#[cfg(test)]
mod tests {
    use super::drain_available;
    use std::sync::mpsc;

    #[test]
    fn empty_but_connected_channel_is_not_a_failure() {
        let (_tx, rx) = mpsc::channel::<u8>();
        let mut messages = Vec::new();

        assert!(drain_available(&rx, &mut messages).is_ok());
        assert!(messages.is_empty());
    }

    #[test]
    fn drains_all_queued_messages() {
        let (tx, rx) = mpsc::channel();
        tx.send(10).unwrap();
        tx.send(20).unwrap();
        let mut messages = Vec::new();

        assert!(drain_available(&rx, &mut messages).is_ok());
        assert_eq!(messages, vec![10, 20]);
    }

    #[test]
    fn disconnected_channel_is_reported() {
        let (tx, rx) = mpsc::channel::<u8>();
        drop(tx);
        let mut messages = Vec::new();

        assert!(drain_available(&rx, &mut messages).is_err());
    }
}
