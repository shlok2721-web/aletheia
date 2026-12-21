//! [`TabBar`] — the row of open-file tabs of the `--text-editor` mode.
//!
//! The normal (SQLite-backed) notes mode has no tabs: this widget only
//! exists for externally loaded files. It knows nothing about buffers or
//! disk; the window (`texteditor/mod.rs`) listens to the callbacks below:
//!
//! * [`TabBar::connect_activate`] `(path, first_time)` — a tab became the
//!   active one. `first_time` is `true` exactly once per tab, the moment
//!   its document must be created and loaded. Restoring a session adds
//!   every tab *unloaded*; only the tab that is actually shown ever reads
//!   its file (see [`TabBar::restore`]).
//! * [`TabBar::connect_close_request`] — veto hook (unsaved changes). Return
//!   `true` to let the tab close right now; return `false` after starting
//!   an async prompt and call [`TabBar::close_path`] when the user agrees.
//! * [`TabBar::connect_closed`] — a tab is gone, drop its document.
//! * [`TabBar::connect_all_closed`] — the last tab was closed.

use aletheia_icons::IconName;
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Label, Orientation, ScrolledWindow};
use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};
use std::rc::Rc;

struct OpenTab {
    path: PathBuf,
    /// `true` once the tab has been activated at least once.
    loaded: Cell<bool>,
    row: GtkBox,
    dot: gtk::Image,
}

type ActivateHandler = Box<dyn Fn(&Path, bool)>;
type PathHandler = Box<dyn Fn(&Path)>;
type CloseRequestHandler = Box<dyn Fn(&Path) -> bool>;

pub struct TabBar {
    scroller: ScrolledWindow,
    row: GtkBox,
    tabs: RefCell<Vec<Rc<OpenTab>>>,
    active: Cell<Option<usize>>,
    on_activate: RefCell<Option<ActivateHandler>>,
    on_closed: RefCell<Option<PathHandler>>,
    on_close_request: RefCell<Option<CloseRequestHandler>>,
    on_all_closed: RefCell<Option<Box<dyn Fn()>>>,
}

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
        // Mouse wheel over the bar scrolls it sideways.
        let wheel = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::HORIZONTAL,
        );
        {
            let scroller = scroller.clone();
            wheel.connect_scroll(move |_, dx, dy| {
                let adj = scroller.hadjustment();
                adj.set_value(adj.value() + (dx + dy) * 48.0);
                glib::Propagation::Stop
            });
        }
        scroller.add_controller(wheel);
        scroller.set_visible(false);

        Rc::new(Self {
            scroller,
            row,
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(None),
            on_activate: RefCell::new(None),
            on_closed: RefCell::new(None),
            on_close_request: RefCell::new(None),
            on_all_closed: RefCell::new(None),
        })
    }

    pub fn widget(&self) -> &ScrolledWindow {
        &self.scroller
    }

    pub fn connect_activate(self: &Rc<Self>, f: impl Fn(&Path, bool) + 'static) {
        *self.on_activate.borrow_mut() = Some(Box::new(f));
    }

    pub fn connect_closed(self: &Rc<Self>, f: impl Fn(&Path) + 'static) {
        *self.on_closed.borrow_mut() = Some(Box::new(f));
    }

    pub fn connect_close_request(self: &Rc<Self>, f: impl Fn(&Path) -> bool + 'static) {
        *self.on_close_request.borrow_mut() = Some(Box::new(f));
    }

    pub fn connect_all_closed(self: &Rc<Self>, f: impl Fn() + 'static) {
        *self.on_all_closed.borrow_mut() = Some(Box::new(f));
    }

    /// Open `path` as a tab. An already-open file is re-used (never
    /// duplicated); with `activate == false` the tab is appended unloaded and
    /// the current tab stays active.
    pub fn open(self: &Rc<Self>, path: &Path, activate: bool) {
        let path = canonicalize_best_effort(path);
        if let Some(idx) = self.index_of(&path) {
            if activate {
                self.activate(idx);
            }
            return;
        }
        let tab = self.build_tab(path);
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

    fn index_of(&self, path: &Path) -> Option<usize> {
        self.tabs.borrow().iter().position(|t| t.path == path)
    }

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
        self.scroll_into_view(&tab);
        if let Some(f) = self.on_activate.borrow().as_ref() {
            f(&tab.path, !was_loaded);
        }
    }

    pub fn activate_path(self: &Rc<Self>, path: &Path) {
        if let Some(i) = self.index_of(&canonicalize_best_effort(path)) {
            self.activate(i);
        }
    }

    /// Ctrl+Tab / Ctrl+Shift+Tab: cycle (wraps around).
    pub fn cycle(self: &Rc<Self>, forward: bool) {
        let n = self.len();
        if n < 2 {
            return;
        }
        let cur = self.active.get().unwrap_or(0);
        let next = if forward {
            (cur + 1) % n
        } else {
            (cur + n - 1) % n
        };
        self.activate(next);
    }

    /// Ask to close the tab at `index` (runs the veto hook first).
    pub fn request_close(self: &Rc<Self>, index: usize) {
        let Some(path) = self.tabs.borrow().get(index).map(|t| t.path.clone()) else {
            return;
        };
        let allowed = match self.on_close_request.borrow().as_ref() {
            Some(f) => f(&path),
            None => true,
        };
        if allowed {
            self.close(index);
        }
    }

    pub fn request_close_active(self: &Rc<Self>) {
        if let Some(i) = self.active.get() {
            self.request_close(i);
        }
    }

    /// Close the tab at `index` unconditionally.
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
        if let Some(f) = self.on_closed.borrow().as_ref() {
            f(&tab.path);
        }

        let remaining = self.tabs.borrow().len();
        if remaining == 0 {
            self.active.set(None);
            self.scroller.set_visible(false);
            if let Some(f) = self.on_all_closed.borrow().as_ref() {
                f();
            }
            return;
        }
        if let Some(active) = self.active.get() {
            if active > index {
                self.active.set(Some(active - 1));
            }
        }
        if removed_was_active {
            let next = index.min(remaining - 1);
            self.active.set(None);
            self.activate(next);
        } else {
            self.restyle_active();
        }
    }

    /// Close by path, unconditionally (used after a "Discard"/"Save" answer).
    pub fn close_path(self: &Rc<Self>, path: &Path) {
        if let Some(i) = self.index_of(&canonicalize_best_effort(path)) {
            self.close(i);
        }
    }

    pub fn set_dirty(&self, path: &Path, dirty: bool) {
        if let Some(idx) = self.index_of(path) {
            self.tabs.borrow()[idx].dot.set_visible(dirty);
        }
    }

    pub fn len(&self) -> usize {
        self.tabs.borrow().len()
    }

    #[allow(dead_code)]
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn active_path(&self) -> Option<PathBuf> {
        let i = self.active.get()?;
        self.tabs.borrow().get(i).map(|t| t.path.clone())
    }

    /// All open files in tab order, plus the active index.
    pub fn snapshot(&self) -> (Vec<PathBuf>, Option<usize>) {
        (
            self.tabs.borrow().iter().map(|t| t.path.clone()).collect(),
            self.active.get(),
        )
    }

    /// Re-add a saved tab list. Every tab is appended **unloaded**; only
    /// `active` is then activated (and therefore read from disk).
    pub fn restore(self: &Rc<Self>, paths: &[PathBuf], active: Option<usize>) {
        for p in paths {
            self.open(p, false);
        }
        if let Some(p) = active.and_then(|i| paths.get(i)) {
            self.activate_path(p);
        } else if !paths.is_empty() {
            self.activate(0);
        }
    }

    // --- widget building ----------------------------------------------

    fn build_tab(self: &Rc<Self>, path: PathBuf) -> Rc<OpenTab> {
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        let row = GtkBox::new(Orientation::Horizontal, 4);
        row.add_css_class("al-tab");
        row.set_tooltip_text(Some(&path.display().to_string()));

        let dot = gtk::Image::builder()
            .icon_name("media-record-symbolic")
            .pixel_size(6)
            .css_classes(["al-tab-dirty-dot"])
            .visible(false)
            .build();
        let label = Label::builder()
            .label(&title)
            .halign(Align::Start)
            .css_classes(["al-tab-label"])
            .build();
        label.set_ellipsize(pango::EllipsizeMode::End);
        label.set_max_width_chars(22);

        let close_btn = crate::widgets::IconButton::with_size(IconName::Close, 11);
        close_btn.set_css_classes(&["al-tab-close"]);
        close_btn.set_tooltip("Close tab (Ctrl+W)");

        row.append(&dot);
        row.append(&label);
        row.append(&close_btn.widget);

        let click = gtk::GestureClick::new();
        {
            let this = self.clone();
            let row_weak = row.downgrade();
            click.connect_released(move |_, _, _, _| {
                if let Some(row) = row_weak.upgrade() {
                    if let Some(idx) = this.row_index(&row) {
                        this.activate(idx);
                    }
                }
            });
        }
        row.add_controller(click);

        // Middle-click closes, like a browser.
        let middle = gtk::GestureClick::builder().button(2).build();
        {
            let this = self.clone();
            let row_weak = row.downgrade();
            middle.connect_released(move |_, _, _, _| {
                if let Some(row) = row_weak.upgrade() {
                    if let Some(idx) = this.row_index(&row) {
                        this.request_close(idx);
                    }
                }
            });
        }
        row.add_controller(middle);

        {
            let this = self.clone();
            let row_weak = row.downgrade();
            close_btn.connect_clicked(move |_| {
                if let Some(row) = row_weak.upgrade() {
                    if let Some(idx) = this.row_index(&row) {
                        this.request_close(idx);
                    }
                }
            });
        }

        Rc::new(OpenTab {
            path,
            loaded: Cell::new(false),
            row,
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

    /// Keep the active tab visible when there are more tabs than fit.
    fn scroll_into_view(&self, tab: &Rc<OpenTab>) {
        let scroller = self.scroller.clone();
        let row = tab.row.clone();
        glib::idle_add_local_once(move || {
            if let Some(b) = row.compute_bounds(&scroller) {
                let adj = scroller.hadjustment();
                let (x, w) = (b.x() as f64, b.width() as f64);
                let page = adj.page_size();
                if x < 0.0 {
                    adj.set_value(adj.value() + x);
                } else if x + w > page {
                    adj.set_value(adj.value() + (x + w - page));
                }
            }
        });
    }
}

/// Best-effort `std::fs::canonicalize`, so one file opened via two spellings
/// is one tab.
pub fn canonicalize_best_effort(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}
