//! [`TabBar`] — the row of open-note (and open-*file*) tabs above the
//! editor header, making the editor pane behave like a text editor with
//! tabs (GNOME Text Editor / a browser) instead of a single always-one-
//! note view.
//!
//! ## The two things this was asked to do
//! 1. **A tab stays open until you explicitly close it.** Switching the
//!    sidebar/note-list selection, or clicking a link to another note, no
//!    longer *replaces* whatever was open — it adds (or activates) a tab,
//!    and every previously opened tab is still sitting in the bar when you
//!    come back to it.
//! 2. **A tab's content is not loaded until you switch to it.** Adding a
//!    tab (see [`TabBar::open`] with `activate = false`) only creates the
//!    button; the note body / file bytes are read from
//!    `aletheia-storage` / disk — via whatever [`TabBar::connect_activate`]
//!    callback `EditorPane` wires up — **only** the first time that tab
//!    becomes the active one ([`OpenTab::loaded`] flips `false` → `true`
//!    right there). `EditorPane` doesn't keep a separate `GtkTextBuffer`
//!    per tab (this app's editor pane has always been "one shared buffer,
//!    reloaded on switch" — see `editor/mod.rs::load_note_in_mode`), so
//!    switching *back* to an already-loaded tab re-reads it too; "lazy"
//!    here means "not read just because the tab exists", not "cached
//!    forever in memory". A future per-tab buffer cache is a reasonable
//!    next step (see the TODO on [`OpenTab::loaded`]) but is a bigger,
//!    separate change from "don't load tabs I haven't clicked".
//!
//! ## `TabSource::File` — the "outside files" viewer
//! A tab doesn't have to be a note in the vault. [`TabSource::File`] opens
//! an arbitrary path from disk (this is the GNOME-Text-Editor-replacement
//! part of the ask) — `EditorPane` is expected to render it read/write in
//! the same source view, syntax-highlighted via `aletheia_render_gtk::syntax`
//! by the file's extension, but *not* run it through the Markdown
//! renderer or save it back into `aletheia-storage`.

use aletheia_core::NoteId;
use aletheia_icons::IconName;
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Label, Orientation, ScrolledWindow};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

/// What a tab points at. `PartialEq` is used to find an already-open tab
/// instead of opening a duplicate (see [`TabBar::open`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TabSource {
    Note(NoteId),
    /// Canonicalized where possible (see [`TabBar::open`]) so the same
    /// file opened two different (but equivalent) ways is one tab.
    File(PathBuf),
}

impl TabSource {
    /// The `"note:<uuid>"` / `"file:<path>"` form persisted in
    /// `UiConfig::open_tabs` (see `config.rs`) and read back by
    /// [`TabBar::restore`].
    fn to_config_token(&self) -> String {
        match self {
            TabSource::Note(id) => format!("note:{id}"),
            TabSource::File(p) => format!("file:{}", p.display()),
        }
    }

    fn from_config_token(s: &str) -> Option<Self> {
        if let Some(rest) = s.strip_prefix("note:") {
            rest.parse().ok().map(TabSource::Note)
        } else {
            s.strip_prefix("file:")
                .map(|rest| TabSource::File(PathBuf::from(rest)))
        }
    }
}

struct OpenTab {
    source: TabSource,
    title: RefCell<String>,
    /// Shown as a small dot on the tab when `true` (unsaved changes).
    dirty: Cell<bool>,
    /// Flips to `true` the first time this tab is activated. See the
    /// module doc for exactly what "loaded" means here.
    ///
    /// TODO(perf): if reopening a big note/file on every tab switch ever
    /// shows up as sluggish, this is the field to extend into a real
    /// per-tab buffer cache (`RefCell<Option<TextBuffer>>` alongside it)
    /// rather than changing the activation contract.
    loaded: Cell<bool>,
    row: GtkBox,
    label: Label,
    dot: gtk::Image,
}

/// The tab bar widget. Owns the tab list and the row of buttons; knows
/// nothing about `aletheia-storage` or the text buffers themselves —
/// [`TabBar::connect_activate`]'s callback is where `EditorPane` actually
/// loads a note/file into the shared source/preview buffers.
pub struct TabBar {
    scroller: ScrolledWindow,
    row: GtkBox,
    tabs: RefCell<Vec<Rc<OpenTab>>>,
    active: Cell<Option<usize>>,
    on_activate: RefCell<Option<ActivateHandler>>,
    on_all_closed: RefCell<Option<Box<dyn Fn()>>>,
}

type ActivateHandler = Box<dyn Fn(&TabSource, bool)>;

impl TabBar {
    pub fn new() -> Rc<Self> {
        let row = GtkBox::new(Orientation::Horizontal, 2);
        row.add_css_class("al-tab-bar-row");
        let scroller = ScrolledWindow::builder()
            .child(&row)
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .css_classes(["al-tab-bar"])
            .build();
        // Only visible once at least one tab is open; an empty editor
        // pane (nothing opened yet this session) shouldn't show a bare
        // strip above the breadcrumb.
        scroller.set_visible(false);

        Rc::new(Self {
            scroller,
            row,
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(None),
            on_activate: RefCell::new(None),
            on_all_closed: RefCell::new(None),
        })
    }

    pub fn widget(&self) -> &ScrolledWindow {
        &self.scroller
    }

    /// Fired whenever a tab becomes the active one: `(source, already_loaded)`.
    /// `EditorPane` loads the note/file when `already_loaded` is `false`
    /// and just restores/leaves the shared buffer alone otherwise (the
    /// buffer already holds this tab's text — see module docs on what
    /// "loaded" tracks in a one-shared-buffer editor).
    pub fn connect_activate(self: &Rc<Self>, f: impl Fn(&TabSource, bool) + 'static) {
        *self.on_activate.borrow_mut() = Some(Box::new(f));
    }

    /// Fired when the last tab is closed (editor should show its empty state).
    pub fn connect_all_closed(self: &Rc<Self>, f: impl Fn() + 'static) {
        *self.on_all_closed.borrow_mut() = Some(Box::new(f));
    }

    /// Open `source` as a tab titled `title`.
    ///
    /// - If a tab for this exact `source` is already open, it is **not**
    ///   duplicated: the existing tab is reused, and activated iff
    ///   `activate` is true (so clicking the same note twice in the note
    ///   list just refocuses its tab rather than reloading it).
    /// - If `activate` is `false`, the tab is appended but left unloaded
    ///   and the currently active tab (if any) stays active — this is the
    ///   "opened in the background, not loaded" path (e.g. restoring a
    ///   saved session, or a future "open all search results as tabs").
    /// - If `activate` is `true` (the common case: clicking a note in the
    ///   sidebar/note list, following a link, "Open File…"), the new or
    ///   existing tab becomes active and [`Self::connect_activate`]'s
    ///   callback fires.
    pub fn open(self: &Rc<Self>, source: TabSource, title: &str, activate: bool) {
        let source = match source {
            TabSource::File(p) => TabSource::File(canonicalize_best_effort(&p)),
            other => other,
        };
        if let Some(idx) = self.index_of(&source) {
            self.tabs.borrow()[idx].title.replace(title.to_string());
            self.tabs.borrow()[idx].label.set_label(title);
            if activate {
                self.activate(idx);
            }
            return;
        }

        let tab = self.build_tab(source, title);
        self.row.append(&tab.row);
        self.tabs.borrow_mut().push(tab);
        self.scroller.set_visible(true);

        if activate {
            let idx = self.tabs.borrow().len() - 1;
            self.activate(idx);
        } else {
            self.restyle_active();
        }
    }

    fn index_of(&self, source: &TabSource) -> Option<usize> {
        self.tabs.borrow().iter().position(|t| &t.source == source)
    }

    /// Make the tab at `index` active, firing [`Self::connect_activate`].
    /// No-op (does not re-fire the callback) if it's already active — so
    /// autosave/dirty-flag updates elsewhere never accidentally reload it.
    pub fn activate(self: &Rc<Self>, index: usize) {
        if self.active.get() == Some(index) {
            return;
        }
        let Some(tab) = self.tabs.borrow().get(index).cloned() else {
            return;
        };
        self.active.set(Some(index));
        let was_loaded = tab.loaded.replace(true);
        self.restyle_active();
        if let Some(f) = self.on_activate.borrow().as_ref() {
            f(&tab.source, was_loaded);
        }
    }

    /// Close the tab at `index`. If it was the active tab, the next tab
    /// to its right becomes active (or the one to its left if it was
    /// last); if it was the only tab, [`Self::connect_all_closed`] fires
    /// instead.
    pub fn close(self: &Rc<Self>, index: usize) {
        let removed_was_active = self.active.get() == Some(index);
        let tab = {
            let mut tabs = self.tabs.borrow_mut();
            if index >= tabs.len() {
                return;
            }
            tabs.remove(index)
        };
        self.row.remove(&tab.row);

        let remaining = self.tabs.borrow().len();
        if remaining == 0 {
            self.active.set(None);
            self.scroller.set_visible(false);
            if let Some(f) = self.on_all_closed.borrow().as_ref() {
                f();
            }
            return;
        }

        // Shift a stored active index past the removed one back by one so
        // it still points at the same tab.
        if let Some(active) = self.active.get() {
            if active > index {
                self.active.set(Some(active - 1));
            }
        }

        if removed_was_active {
            let next = index.min(remaining - 1);
            self.active.set(None); // force `activate` to actually fire
            self.activate(next);
        } else {
            self.restyle_active();
        }
    }

    /// Mark the tab for `source` dirty/clean (a small dot next to the
    /// title). `EditorPane` calls this from its existing
    /// `connect_changed` / `connect_saved` hooks.
    pub fn set_dirty(&self, source: &TabSource, dirty: bool) {
        if let Some(idx) = self.index_of(source) {
            let tabs = self.tabs.borrow();
            tabs[idx].dirty.set(dirty);
            tabs[idx].dot.set_visible(dirty);
        }
    }

    /// Current tab count (used by `EditorPane` to decide whether to show
    /// its empty state after a note is deleted from under an open tab).
    pub fn len(&self) -> usize {
        self.tabs.borrow().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// If `source` is open in a tab, close it (e.g. the note it points at
    /// was deleted elsewhere in the app). Returns whether anything closed.
    pub fn close_source(self: &Rc<Self>, source: &TabSource) -> bool {
        match self.index_of(source) {
            Some(idx) => {
                self.close(idx);
                true
            }
            None => false,
        }
    }

    // --- persistence (`UiConfig::open_tabs` / `active_tab`) ---------------

    /// `(open_tabs, active_tab)` in `UiConfig`'s on-disk form.
    pub fn serialize(&self) -> (Vec<String>, Option<usize>) {
        let tokens = self
            .tabs
            .borrow()
            .iter()
            .map(|t| t.source.to_config_token())
            .collect();
        (tokens, self.active.get())
    }

    /// Restore a saved tab list. Every tab is appended **unloaded**
    /// (`activate: false`) — including, deliberately, whatever was the
    /// active tab last session: restoring the window should not itself
    /// read every note's body back off disk, only the one the user
    /// actually lands on. After the loop, that one tab is activated
    /// (loading just it), matching "don't load a tab until I move to
    /// it" even across a restart. A saved source that no longer resolves
    /// to a title is skipped by the caller (titles are looked up by
    /// `EditorPane` from the workspace/filesystem before calling this,
    /// since this module doesn't know about either).
    pub fn restore(
        self: &Rc<Self>,
        sources_and_titles: &[(TabSource, String)],
        active: Option<usize>,
    ) {
        for (source, title) in sources_and_titles {
            self.open(source.clone(), title, false);
        }
        if let Some(i) = active {
            if i < sources_and_titles.len() {
                self.activate(i);
            }
        }
    }

    pub fn parse_saved_sources(tokens: &[String]) -> Vec<TabSource> {
        tokens
            .iter()
            .filter_map(|s| TabSource::from_config_token(s))
            .collect()
    }

    // --- widget building ----------------------------------------------

    fn build_tab(self: &Rc<Self>, source: TabSource, title: &str) -> Rc<OpenTab> {
        let row = GtkBox::new(Orientation::Horizontal, 4);
        row.add_css_class("al-tab");

        let dot = gtk::Image::builder()
            .icon_name("media-record-symbolic")
            .pixel_size(6)
            .css_classes(["al-tab-dirty-dot"])
            .visible(false)
            .build();

        let label = Label::builder()
            .label(title)
            .halign(Align::Start)
            .css_classes(["al-tab-label"])
            .build();
        label.set_ellipsize(pango::EllipsizeMode::End);
        label.set_max_width_chars(18);

        let close_btn = crate::widgets::IconButton::with_size(IconName::Close, 11);
        close_btn.set_css_classes(&["al-tab-close"]);
        close_btn.set_tooltip("Close tab");

        row.append(&dot);
        row.append(&label);
        row.append(&close_btn.widget);

        // Clicking anywhere on the row except the close button activates
        // the tab; a `GestureClick` on `row` rather than on `label` alone
        // so the dirty dot and the padding around the label are clickable
        // too.
        let click = gtk::GestureClick::new();
        {
            let this = self.clone();
            let row_weak = row.downgrade();
            click.connect_released(move |_, _, _, _| {
                let Some(row) = row_weak.upgrade() else {
                    return;
                };
                if let Some(idx) = this.row_index(&row) {
                    this.activate(idx);
                }
            });
        }
        row.add_controller(click);

        {
            let this = self.clone();
            let row_weak = row.downgrade();
            close_btn.connect_clicked(move |_| {
                let Some(row) = row_weak.upgrade() else {
                    return;
                };
                if let Some(idx) = this.row_index(&row) {
                    this.close(idx);
                }
            });
        }

        Rc::new(OpenTab {
            source,
            title: RefCell::new(title.to_string()),
            dirty: Cell::new(false),
            loaded: Cell::new(false),
            row,
            label,
            dot,
        })
    }

    fn row_index(&self, row: &GtkBox) -> Option<usize> {
        self.tabs.borrow().iter().position(|t| &t.row == row)
    }

    fn restyle_active(&self) {
        let active = self.active.get();
        for (i, tab) in self.tabs.borrow().iter().enumerate() {
            if Some(i) == active {
                tab.row.add_css_class("active");
            } else {
                tab.row.remove_css_class("active");
            }
        }
    }
}

/// Best-effort `std::fs::canonicalize`; falls back to the path as given
/// (e.g. a file that doesn't exist yet, or a permissions error) so
/// opening still works, just without the "same file, different spelling"
/// de-duplication `canonicalize` would otherwise give for free.
fn canonicalize_best_effort(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}
