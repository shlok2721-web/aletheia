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
//!
//! Every tab is the same width (about [`TITLE_CHARS`] characters of title):
//! with many files open the row scrolls sideways instead of squeezing names.
//! The button at its end lists all open files, with a filter field.
//!
//! Right-click a tab for a small file-manager-style menu: *Copy file
//! location*, *Rename…*, *Open in terminal* and *Delete file…*. The first
//! two are handled locally (clipboard, spawning a terminal emulator); the
//! other two only touch the window's open document and disk state, so they
//! are reported up through [`TabBar::connect_rename_requested`] and
//! [`TabBar::connect_delete_requested`] for the window (`texteditor/mod.rs`)
//! to carry out.

use crate::widgets::{danger_menu_item, menu_item, menu_separator};
use aletheia_icons::{IconName, IconVariant};
use gtk::prelude::*;
use gtk::{Align, Box as GtkBox, Label, Orientation, ScrolledWindow};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;

struct OpenTab {
    path: PathBuf,
    /// `true` once the tab has been activated at least once.
    loaded: Cell<bool>,
    row: GtkBox,
    dot: gtk::Image,
    label: Label,
}

/// Width of a tab's title, in characters.
const TITLE_CHARS: i32 = 15;

type ActivateHandler = Box<dyn Fn(&Path, bool)>;
type PathHandler = Box<dyn Fn(&Path)>;
type CloseRequestHandler = Box<dyn Fn(&Path) -> bool>;

pub struct TabBar {
    /// The scrolling tab row plus the "all open files" button.
    bar: GtkBox,
    list_button: gtk::MenuButton,
    scroller: ScrolledWindow,
    row: GtkBox,
    tabs: RefCell<Vec<Rc<OpenTab>>>,
    active: Cell<Option<usize>>,
    /// The right-click menu's popover. Its content (`gtk::Box` of buttons)
    /// is rebuilt fresh on every open, since the buttons' callbacks close
    /// over whichever path was clicked (see [`TabBar::open_context_menu`]).
    context_menu: gtk::Popover,
    on_activate: RefCell<Option<ActivateHandler>>,
    on_closed: RefCell<Option<PathHandler>>,
    on_close_request: RefCell<Option<CloseRequestHandler>>,
    on_all_closed: RefCell<Option<Box<dyn Fn()>>>,
    on_rename_requested: RefCell<Option<PathHandler>>,
    on_delete_requested: RefCell<Option<PathHandler>>,
}

impl TabBar {
    pub fn new() -> Rc<Self> {
        let row = GtkBox::new(Orientation::Horizontal, 2);
        row.add_css_class("al-tab-bar-row");
        let scroller = ScrolledWindow::builder()
            .child(&row)
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .hexpand(true)
            .build();
        // Mouse wheel over the bar scrolls it sideways.
        let wheel = gtk::EventControllerScroll::new(
            gtk::EventControllerScrollFlags::VERTICAL | gtk::EventControllerScrollFlags::HORIZONTAL,
        );
        {
            let scroller = scroller.clone();
            wheel.connect_scroll(move |ctrl, dx, dy| {
                // A wheel reports notches, a touchpad reports pixels.
                let touchpad = ctrl
                    .current_event_device()
                    .is_some_and(|d| d.source() == gdk::InputSource::Touchpad);
                let step = if touchpad { 1.0 } else { 90.0 };
                let adj = scroller.hadjustment();
                adj.set_value(adj.value() + (dx + dy) * step);
                glib::Propagation::Stop
            });
        }
        scroller.add_controller(wheel);

        let chevron =
            gtk::Image::from_resource(&IconName::ChevronDown.resource_path(IconVariant::Default));
        chevron.set_pixel_size(14);
        let list_button = gtk::MenuButton::builder()
            .child(&chevron)
            .tooltip_text("All open files")
            .valign(Align::Center)
            .css_classes(["al-tab-list-button"])
            .build();

        let bar = GtkBox::new(Orientation::Horizontal, 4);
        bar.add_css_class("al-tab-bar");
        bar.append(&scroller);
        bar.append(&list_button);
        bar.set_visible(false);

        // The tab-row context menu. Parented to `row` (rather than the
        // scroller) so `compute_point` below has a stable, always-present
        // coordinate space to translate click positions into.
        let context_menu = gtk::Popover::new();
        context_menu.set_has_arrow(false);
        context_menu.set_halign(Align::Start);
        context_menu.add_css_class("al-context-menu");
        context_menu.set_parent(&row);
        {
            let popover = context_menu.clone();
            row.connect_destroy(move |_| popover.unparent());
        }

        let this = Rc::new(Self {
            bar,
            list_button,
            scroller,
            row,
            tabs: RefCell::new(Vec::new()),
            active: Cell::new(None),
            context_menu,
            on_activate: RefCell::new(None),
            on_closed: RefCell::new(None),
            on_close_request: RefCell::new(None),
            on_all_closed: RefCell::new(None),
            on_rename_requested: RefCell::new(None),
            on_delete_requested: RefCell::new(None),
        });

        // The file list is built each time it is opened, so it is never stale.
        let popover = gtk::Popover::new();
        popover.add_css_class("al-tab-list");
        let weak = Rc::downgrade(&this);
        popover.connect_show(move |popover| {
            if let Some(this) = weak.upgrade() {
                this.fill_file_list(popover);
            }
        });
        this.list_button.set_popover(Some(&popover));
        this
    }

    pub fn widget(&self) -> &GtkBox {
        &self.bar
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

    /// "Rename…" was chosen from a tab's right-click menu. The window
    /// should prompt for a new name and, if accepted, rename the file on
    /// disk and swap the tab over to the new path.
    pub fn connect_rename_requested(self: &Rc<Self>, f: impl Fn(&Path) + 'static) {
        *self.on_rename_requested.borrow_mut() = Some(Box::new(f));
    }

    /// "Delete file…" was chosen from a tab's right-click menu. The window
    /// should confirm, then delete the file and close the tab.
    pub fn connect_delete_requested(self: &Rc<Self>, f: impl Fn(&Path) + 'static) {
        *self.on_delete_requested.borrow_mut() = Some(Box::new(f));
    }

    /// Open `path` as a tab. An already-open file is re-used (never
    /// duplicated); with `activate == false` the tab is appended unloaded and
    /// the current tab stays active.
    pub fn open(self: &Rc<Self>, path: &Path, activate: bool) {
        let index = self.append(&canonicalize_best_effort(path));
        self.update_titles();
        if activate {
            self.activate(index);
        }
    }

    /// Add an unloaded tab for `path` (or find the existing one) and return
    /// its position. Nothing is read from the file.
    fn append(self: &Rc<Self>, path: &Path) -> usize {
        if let Some(index) = self.index_of(path) {
            return index;
        }
        let tab = self.build_tab(path.to_path_buf());
        self.row.append(&tab.row);
        self.tabs.borrow_mut().push(tab);
        self.bar.set_visible(true);
        self.len() - 1
    }

    /// Swap the tab of `old` for one on `new`, in the same position. The new
    /// tab is activated only if the old one was active, so no other file gets
    /// loaded along the way.
    pub fn replace(self: &Rc<Self>, old: &Path, new: &Path) {
        let Some(position) = self.index_of(old) else {
            return;
        };
        let was_active = self.active.get() == Some(position);
        self.open(new, was_active);
        // `old` is no longer active here, so closing it activates nothing.
        self.close_path(old);
        if let Some(from) = self.index_of(&canonicalize_best_effort(new)) {
            self.move_tab(from, position);
        }
    }

    fn move_tab(&self, from: usize, to: usize) {
        let active = self.active_path();
        {
            let mut tabs = self.tabs.borrow_mut();
            if from >= tabs.len() || to >= tabs.len() || from == to {
                return;
            }
            let tab = tabs.remove(from);
            tabs.insert(to, tab.clone());
            let previous = to.checked_sub(1).map(|i| tabs[i].row.clone());
            self.row.reorder_child_after(&tab.row, previous.as_ref());
        }
        self.active.set(active.and_then(|p| self.index_of(&p)));
    }

    /// Files that share a name get their folder's name in front.
    fn update_titles(&self) {
        let tabs = self.tabs.borrow();
        let mut count: HashMap<String, usize> = HashMap::new();
        for tab in tabs.iter() {
            *count.entry(file_title(&tab.path)).or_default() += 1;
        }
        for tab in tabs.iter() {
            let name = file_title(&tab.path);
            let title = match tab.path.parent().and_then(Path::file_name) {
                Some(dir) if count[&name] > 1 => format!("{}/{name}", dir.to_string_lossy()),
                _ => name,
            };
            tab.label.set_label(&title);
        }
    }

    /// Whether the "all open files" list is showing (it then owns the keys).
    pub fn list_is_open(&self) -> bool {
        self.list_button.popover().is_some_and(|p| p.is_visible())
    }

    /// Contents of the "all open files" popover: a filter field over a list.
    fn fill_file_list(self: &Rc<Self>, popover: &gtk::Popover) {
        let search = gtk::SearchEntry::new();
        search.set_placeholder_text(Some("Filter open files"));
        let list = gtk::ListBox::new();
        list.set_selection_mode(gtk::SelectionMode::Browse);

        let mut names = Vec::new();
        for (i, tab) in self.tabs.borrow().iter().enumerate() {
            let line = GtkBox::new(Orientation::Vertical, 0);
            let name = Label::new(Some(&file_title(&tab.path)));
            name.set_xalign(0.0);
            name.set_ellipsize(pango::EllipsizeMode::Middle);
            let folder = tab.path.parent().unwrap_or(&tab.path).display().to_string();
            let folder = Label::new(Some(&folder));
            folder.set_xalign(0.0);
            folder.set_ellipsize(pango::EllipsizeMode::Start);
            folder.set_max_width_chars(44);
            folder.add_css_class("al-tab-list-folder");
            line.append(&name);
            line.append(&folder);
            list.append(&line);
            if Some(i) == self.active.get() {
                list.select_row(list.row_at_index(i as i32).as_ref());
            }
            names.push(tab.path.to_string_lossy().to_lowercase());
        }

        let names = Rc::new(names);
        let matches = {
            let names = names.clone();
            let search = search.clone();
            Rc::new(move |i: usize| names[i].contains(&search.text().to_lowercase()))
        };
        {
            let matches = matches.clone();
            list.set_filter_func(move |row| matches(row.index() as usize));
        }
        {
            let list = list.clone();
            search.connect_search_changed(move |_| list.invalidate_filter());
        }

        {
            let popover = popover.downgrade();
            search.connect_stop_search(move |_| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
            });
        }

        let choose = {
            let weak = Rc::downgrade(self);
            let popover = popover.downgrade();
            Rc::new(move |index: usize| {
                if let Some(popover) = popover.upgrade() {
                    popover.popdown();
                }
                // After the popover has given focus back, so the document
                // ends up with it.
                let weak = weak.clone();
                glib::idle_add_local_once(move || {
                    if let Some(this) = weak.upgrade() {
                        this.activate(index);
                    }
                });
            })
        };
        {
            let choose = choose.clone();
            list.connect_row_activated(move |_, row| choose(row.index() as usize));
        }
        {
            let count = names.len();
            search.connect_activate(move |_| {
                if let Some(index) = (0..count).find(|&i| matches(i)) {
                    choose(index);
                }
            });
        }

        let scroller = ScrolledWindow::builder()
            .child(&list)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .propagate_natural_height(true)
            .max_content_height(420)
            .min_content_width(340)
            .build();
        let content = GtkBox::new(Orientation::Vertical, 6);
        content.append(&search);
        content.append(&scroller);
        popover.set_child(Some(&content));
        search.grab_focus();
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
        self.update_titles();
        if let Some(f) = self.on_closed.borrow().as_ref() {
            f(&tab.path);
        }

        let remaining = self.tabs.borrow().len();
        if remaining == 0 {
            self.active.set(None);
            self.bar.set_visible(false);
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
            // Opacity, not visibility: the tab keeps the same width.
            self.tabs.borrow()[idx]
                .dot
                .set_opacity(if dirty { 1.0 } else { 0.0 });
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
            self.append(&canonicalize_best_effort(p));
        }
        self.update_titles();
        if let Some(p) = active.and_then(|i| paths.get(i)) {
            self.activate_path(p);
        } else if !paths.is_empty() {
            self.activate(0);
        }
    }

    // --- widget building ----------------------------------------------

    fn build_tab(self: &Rc<Self>, path: PathBuf) -> Rc<OpenTab> {
        let row = GtkBox::new(Orientation::Horizontal, 4);
        row.add_css_class("al-tab");
        row.set_tooltip_text(Some(&path.display().to_string()));

        let dot = gtk::Image::builder()
            .icon_name("media-record-symbolic")
            .pixel_size(6)
            .css_classes(["al-tab-dirty-dot"])
            .opacity(0.0)
            .build();
        let label = Label::builder()
            .xalign(0.0)
            .css_classes(["al-tab-label"])
            .build();
        // Middle, so both the start of the name and the extension stay.
        label.set_ellipsize(pango::EllipsizeMode::Middle);
        label.set_width_chars(TITLE_CHARS);
        label.set_max_width_chars(TITLE_CHARS);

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

        // Right-click: file-manager-style context menu.
        let right = gtk::GestureClick::builder().button(3).build();
        {
            let this = self.clone();
            let row_weak = row.downgrade();
            right.connect_pressed(move |_, _, x, y| {
                let Some(row) = row_weak.upgrade() else {
                    return;
                };
                let Some(idx) = this.row_index(&row) else {
                    return;
                };
                let Some(path) = this.tabs.borrow().get(idx).map(|t| t.path.clone()) else {
                    return;
                };
                this.open_context_menu(&path, &row, x, y);
            });
        }
        row.add_controller(right);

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
            label,
        })
    }

    fn row_index(&self, row: &GtkBox) -> Option<usize> {
        self.tabs.borrow().iter().position(|t| &t.row == row)
    }

    /// Build and show the right-click menu for the tab at `path`. Rebuilt
    /// from scratch on every open (cheap: four buttons) so each button's
    /// callback can simply close over `path` by value.
    fn open_context_menu(self: &Rc<Self>, path: &Path, row: &GtkBox, x: f64, y: f64) {
        let popover = self.context_menu.clone();
        let menu = GtkBox::new(Orientation::Vertical, 0);

        let copy_loc = menu_item("Copy file location");
        {
            let popover = popover.clone();
            let path = path.to_path_buf();
            copy_loc.connect_clicked(move |_| {
                popover.popdown();
                if let Some(display) = gdk::Display::default() {
                    display.clipboard().set_text(&path.display().to_string());
                }
            });
        }
        menu.append(&copy_loc);

        let rename = menu_item("Rename…");
        {
            let this = self.clone();
            let popover = popover.clone();
            let path = path.to_path_buf();
            rename.connect_clicked(move |_| {
                popover.popdown();
                if let Some(f) = this.on_rename_requested.borrow().as_ref() {
                    f(&path);
                }
            });
        }
        menu.append(&rename);

        let terminal = menu_item("Open in terminal");
        {
            let popover = popover.clone();
            let dir = path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| path.to_path_buf());
            terminal.connect_clicked(move |_| {
                popover.popdown();
                open_terminal_at(&dir);
            });
        }
        menu.append(&terminal);

        menu.append(&menu_separator());

        let delete = danger_menu_item("Delete file…");
        {
            let this = self.clone();
            let popover = popover.clone();
            let path = path.to_path_buf();
            delete.connect_clicked(move |_| {
                popover.popdown();
                if let Some(f) = this.on_delete_requested.borrow().as_ref() {
                    f(&path);
                }
            });
        }
        menu.append(&delete);

        popover.set_child(Some(&menu));
        let Some(point) =
            row.compute_point(&self.row, &gtk::graphene::Point::new(x as f32, y as f32))
        else {
            return;
        };
        popover.set_pointing_to(Some(&gdk::Rectangle::new(
            point.x() as i32,
            point.y() as i32,
            1,
            1,
        )));
        popover.popup();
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
        let parent = self.row.clone();
        // Wait until the tab has a size: at start-up and for a new tab the
        // layout has not run yet.
        tab.row.add_tick_callback(move |row, _| {
            if row.width() == 0 {
                return glib::ControlFlow::Continue;
            }
            if let Some(b) = row.compute_bounds(&parent) {
                let x = f64::from(b.x());
                scroller
                    .hadjustment()
                    .clamp_page(x, x + f64::from(b.width()));
            }
            glib::ControlFlow::Break
        });
    }
}

fn file_title(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

/// Best-effort `std::fs::canonicalize`, so one file opened via two spellings
/// is one tab.
pub fn canonicalize_best_effort(p: &Path) -> PathBuf {
    std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf())
}

/// Best-effort "open a terminal here". There's no desktop-agnostic portal
/// for this, so try a handful of common terminal emulators in turn — `foot`
/// first, since that's what this project actually uses — and give up
/// quietly if none of them is installed. Each candidate is spawned with
/// `dir` as its own working directory, which is enough for its shell to
/// start there — no "--working-directory" flag needed.
fn open_terminal_at(dir: &Path) {
    const CANDIDATES: &[&str] = &[
        "foot",
        "gnome-terminal",
        "konsole",
        "xfce4-terminal",
        "tilix",
        "alacritty",
        "kitty",
        "x-terminal-emulator",
        "xterm",
    ];
    for bin in CANDIDATES {
        match std::process::Command::new(bin).current_dir(dir).spawn() {
            Ok(mut child) => {
                // Reap it once it exits (off the UI thread) instead of
                // leaving a zombie process behind.
                std::thread::spawn(move || {
                    let _ = child.wait();
                });
                return;
            }
            Err(_) => continue,
        }
    }
    log::warn!("no terminal emulator found to open at {}", dir.display());
}
