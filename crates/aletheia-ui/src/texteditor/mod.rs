//! `aletheia --text-editor`: a multi-tab plain-text editor for **external
//! files**. It is a separate mode — it never opens the notes database, shows
//! no Markdown rendering and no notebooks — and the normal notes mode has no
//! tabs.
//!
//! * Every file is its own tab with its own buffer (undo history, caret and
//!   scroll position survive tab switches).
//! * The open tabs, the active tab and each file's caret/scroll line are saved
//!   to `~/.config/aletheia/text-editor.json` ([`session`]) and restored on the
//!   next start. Restored tabs are **not read** until you switch to them.
//! * Raw (unrendered) text is coloured by a GtkSourceView scheme generated
//!   from the app palette (`aletheia_render_gtk::scheme`), language picked
//!   from the file name (Markdown included).
//! * **Markdown files open rendered** (headings, tables, code blocks, links)
//!   and flip to the coloured source editor with Ctrl+E (Esc goes back). This
//!   replaced the old stand-alone Markdown viewer (`mdfile`): `aletheia
//!   notes.md` and `aletheia --text-editor notes.md` now land in the same
//!   window.
//! * Big files open at once and fill in progressively — see [`bigfile`] and
//!   [`doc`].
//! * Right-click a tab for a file-manager-style menu: copy its file
//!   location, rename it, open a terminal in its folder, or delete it from
//!   disk (see [`tabs::TabBar`]'s doc comment).
//! * Select some text and right-click (or the Menu key) in the editor itself
//!   for "Hide selected text" — keeps it on screen and in the file, but out
//!   of the clipboard; see [`doc::Doc::hide_selection`].
//!
//! Shortcuts: Ctrl+O open · Ctrl+S save · Ctrl+Shift+S save all · Ctrl+W close
//! tab · Ctrl+Tab / Ctrl+Shift+Tab (or Ctrl+PgDn/PgUp) switch tabs · Ctrl+G
//! go to line (`1200`) or percentage (`75%`) · Ctrl+F find · Ctrl+H replace ·
//! Ctrl +/-/0 zoom · F11 fullscreen · (Markdown) Ctrl+E rendered/source,
//! Esc back to rendered, Home/End top/bottom of the rendered view.

mod bigfile;
mod checker;
mod doc;
mod lint;
mod session;
mod tabs;

use crate::config::UiConfig;
use crate::style;
use crate::widgets::{confirm, prompt_text, FindBar};
use checker::Checker;
use doc::{Doc, DocEvent, DocHook, Jump};
use gio::prelude::*;
use gtk::prelude::*;
use session::{Session, TabState};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use tabs::TabBar;

const APP_TITLE: &str = "Aletheia Text Editor";
/// How often the caret/scroll positions are written to the session file
/// (only when something actually changed).
const SESSION_SAVE_SECS: u32 = 10;

struct Inner {
    window: gtk::ApplicationWindow,
    tabs: Rc<TabBar>,
    stack: gtk::Stack,
    docs: RefCell<HashMap<PathBuf, Rc<Doc>>>,
    find_bar: FindBar,
    pos_label: gtk::Label,
    lang_label: gtk::Label,
    msg_label: gtk::Label,
    /// Status-bar syntax summary of the active Python / shell file.
    check_button: gtk::Button,
    checkers: RefCell<HashMap<PathBuf, Rc<Checker>>>,
    cfg: Rc<RefCell<UiConfig>>,
    scheme: Option<sourceview5::StyleScheme>,
    /// Session as read at start-up: caret/scroll positions for restored tabs.
    session: RefCell<Session>,
    last_saved: RefCell<String>,
    /// Set once the user confirmed closing the window.
    quitting: Cell<bool>,
    /// Set when the GTK window has been destroyed (see [`TextEditorWindow::is_closed`]).
    closed: Cell<bool>,
}

pub struct TextEditorWindow {
    inner: Rc<Inner>,
}

impl TextEditorWindow {
    /// Build the window, restore last session's tabs (only the active one is
    /// read from disk) and show it.
    pub fn new(app: &gtk::Application) -> Rc<Self> {
        sourceview5::init();
        let cfg = Rc::new(RefCell::new(UiConfig::load()));
        style::apply_ui(&cfg.borrow());
        let scheme = load_scheme(&cfg.borrow());
        let session = Session::load();

        let window = gtk::ApplicationWindow::builder()
            .application(app)
            .title(APP_TITLE)
            .default_width(session.width.unwrap_or(1100))
            .default_height(session.height.unwrap_or(760))
            .css_classes(["al-window"])
            .build();
        if session.maximized {
            window.maximize();
        }

        let tabs = TabBar::new();
        let stack = gtk::Stack::builder().hexpand(true).vexpand(true).build();
        let (empty, open_btn) = empty_page();
        stack.add_named(&empty, Some("empty"));
        stack.set_visible_child_name("empty");

        let find_bar = FindBar::new();

        let msg_label = status_label(true);
        let pos_label = status_label(false);
        let lang_label = status_label(false);
        let status = gtk::Box::new(gtk::Orientation::Horizontal, 18);
        status.add_css_class("al-textedit-status");
        let check_button = gtk::Button::builder()
            .css_classes(["al-textedit-check"])
            .visible(false)
            .focus_on_click(false)
            .build();
        status.append(&msg_label);
        status.append(&check_button);
        status.append(&pos_label);
        status.append(&lang_label);

        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.append(tabs.widget());
        // Above the document, not floating over it: an overlay would cover
        // matches in the first lines.
        root.append(find_bar.widget());
        root.append(&stack);
        root.append(&status);
        window.set_child(Some(&root));

        let this = Rc::new(Self {
            inner: Rc::new(Inner {
                window,
                tabs,
                stack,
                docs: RefCell::new(HashMap::new()),
                find_bar,
                pos_label,
                lang_label,
                msg_label,
                check_button,
                checkers: RefCell::new(HashMap::new()),
                cfg,
                scheme,
                session: RefCell::new(session.clone()),
                last_saved: RefCell::new(String::new()),
                quitting: Cell::new(false),
                closed: Cell::new(false),
            }),
        });
        {
            let weak = this.weak();
            this.inner.window.connect_destroy(move |_| {
                if let Some(this) = Self::from_weak(&weak) {
                    this.inner.closed.set(true);
                    for doc in this.inner.docs.borrow().values() {
                        doc.discard_disk_undo();
                    }
                }
            });
        }
        {
            let weak = this.weak();
            open_btn.connect_clicked(move |_| {
                if let Some(this) = Self::from_weak(&weak) {
                    this.open_dialog();
                }
            });
        }
        {
            let weak = this.weak();
            this.inner
                .find_bar
                .connect_deferred_replace(move |query, opts, replacement| {
                    if let Some(this) = Self::from_weak(&weak) {
                        if let Some(doc) = this.active_doc() {
                            doc.replace_all_on_disk(query, opts, replacement);
                        }
                    }
                });
        }
        this.wire_tabs();
        this.wire_keys();
        this.wire_window();
        this.update_status();

        // Restore last session: every tab is added unloaded, only the active
        // one is activated (= read).
        let paths: Vec<PathBuf> = session.tabs.iter().map(|t| t.path.clone()).collect();
        this.inner.tabs.restore(&paths, session.active);

        this.inner.window.present();
        this
    }

    pub fn present(&self) {
        self.inner.window.present();
    }

    /// The window was closed; the owner must build a new one for the next
    /// file (a destroyed `GtkWindow` cannot be shown again).
    pub fn is_closed(&self) -> bool {
        self.inner.closed.get()
    }

    /// Open files as tabs (the last one becomes active). Already-open files
    /// are just activated.
    pub fn open_paths(&self, paths: &[PathBuf]) {
        let files: Vec<&PathBuf> = paths
            .iter()
            .filter(|p| {
                let dir = p.is_dir();
                if dir {
                    log::warn!("{} is a directory; skipped", p.display());
                }
                !dir
            })
            .collect();
        let n = files.len();
        for (i, p) in files.into_iter().enumerate() {
            self.inner.tabs.open(p, i + 1 == n);
        }
        self.inner.window.present();
    }

    fn weak(&self) -> Weak<Inner> {
        Rc::downgrade(&self.inner)
    }

    fn from_weak(w: &Weak<Inner>) -> Option<Self> {
        w.upgrade().map(|inner| Self { inner })
    }

    fn active_doc(&self) -> Option<Rc<Doc>> {
        let p = self.inner.tabs.active_path()?;
        self.inner.docs.borrow().get(&p).cloned()
    }

    // --- tabs ---------------------------------------------------------------

    fn make_hook(&self) -> DocHook {
        let weak = self.weak();
        Rc::new(move |path: &Path, ev: DocEvent| {
            let Some(this) = Self::from_weak(&weak) else {
                return;
            };
            match ev {
                DocEvent::Dirty(d) => this.inner.tabs.set_dirty(path, d),
                DocEvent::Cursor | DocEvent::Progress => {
                    if this.inner.tabs.active_path().as_deref() == Some(path) {
                        this.update_status();
                    }
                }
                DocEvent::Finished | DocEvent::Mode => {
                    if this.inner.tabs.active_path().as_deref() == Some(path) {
                        this.point_find_bar_at_active();
                        this.update_status();
                    }
                }
                DocEvent::Rendered => {
                    if this.inner.tabs.active_path().as_deref() == Some(path) {
                        this.inner.find_bar.refresh_if_open();
                    }
                }
                // Hide/unhide never changes the file, so there's no other
                // event to piggyback the session save on the way Dirty does
                // for an actual edit — save it directly.
                DocEvent::Hidden => this.persist_session(),
            }
        })
    }

    fn wire_tabs(&self) {
        let weak = self.weak();
        self.inner.tabs.connect_activate(move |path, _first_time| {
            let Some(this) = Self::from_weak(&weak) else {
                return;
            };
            this.show_tab(path);
        });

        let weak = self.weak();
        self.inner.tabs.connect_closed(move |path| {
            let Some(this) = Self::from_weak(&weak) else {
                return;
            };
            this.inner.checkers.borrow_mut().remove(path);
            let doc = this.inner.docs.borrow_mut().remove(path);
            if let Some(doc) = doc {
                this.inner.stack.remove(&doc.widget);
            }
            this.inner
                .session
                .borrow_mut()
                .tabs
                .retain(|t| t.path != path);
        });

        let weak = self.weak();
        self.inner.tabs.connect_all_closed(move || {
            let Some(this) = Self::from_weak(&weak) else {
                return;
            };
            this.inner.find_bar.close();
            this.inner.stack.set_visible_child_name("empty");
            this.inner.window.set_title(Some(APP_TITLE));
            this.update_status();
            this.persist_session();
        });

        let weak = self.weak();
        self.inner.tabs.connect_close_request(move |path| {
            let Some(this) = Self::from_weak(&weak) else {
                return true;
            };
            let doc = this.inner.docs.borrow().get(path).cloned();
            match doc {
                Some(doc) if doc.is_dirty() => {
                    this.confirm_close_tab(doc);
                    false
                }
                _ => true,
            }
        });

        let weak = self.weak();
        self.inner.tabs.connect_rename_requested(move |path| {
            if let Some(this) = Self::from_weak(&weak) {
                this.rename_tab(path);
            }
        });

        let weak = self.weak();
        self.inner.tabs.connect_delete_requested(move |path| {
            if let Some(this) = Self::from_weak(&weak) {
                this.delete_tab(path);
            }
        });
    }

    /// Make `path`'s document the visible one, creating and loading it the
    /// first time the tab is shown.
    fn show_tab(&self, path: &Path) {
        let existing = self.inner.docs.borrow().get(path).cloned();
        let doc = match existing {
            Some(d) => d,
            None => {
                let restore = self.inner.session.borrow().position_of(path);
                let hidden = self.inner.session.borrow().hidden_ranges_of(path);
                let doc = Doc::new(
                    path,
                    self.inner.scheme.as_ref(),
                    restore,
                    hidden,
                    self.make_hook(),
                );
                self.inner
                    .stack
                    .add_named(&doc.widget, Some(&path.display().to_string()));
                self.inner
                    .docs
                    .borrow_mut()
                    .insert(path.to_path_buf(), doc.clone());
                // Markdown tabs come back in the mode they were left in.
                if doc.is_markdown() && self.inner.session.borrow().edit_of(path) {
                    doc.set_view_wanted(false);
                }
                // Before loading, so it sees the text arrive.
                let weak = self.weak();
                let checker = Checker::attach(&doc, move || {
                    if let Some(this) = Self::from_weak(&weak) {
                        this.update_check_status();
                    }
                });
                self.inner
                    .checkers
                    .borrow_mut()
                    .insert(path.to_path_buf(), checker);
                // Lazy: the file is read here, the first time its tab is shown.
                doc.load();
                doc
            }
        };
        self.inner
            .stack
            .set_visible_child_name(&path.display().to_string());
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.display().to_string());
        self.inner
            .window
            .set_title(Some(&format!("{name} — {APP_TITLE}")));
        self.point_find_bar_at_active();
        self.update_status();
        doc.focus();
        self.persist_session();
    }

    /// Aim the find/replace bar at whatever is on screen: the rendered
    /// Markdown (search only) or the source buffer (search + replace).
    fn point_find_bar_at_active(&self) {
        let Some(doc) = self.active_doc() else {
            return;
        };
        if doc.is_viewing() {
            if let Some(p) = doc.preview() {
                self.inner.find_bar.set_target(
                    p.md.buffer(),
                    &p.view,
                    &p.match_tag,
                    &p.active_tag,
                    false,
                );
                self.inner.find_bar.set_deferred_replace(false);
                return;
            }
        }
        self.inner.find_bar.set_target(
            doc.buffer.upcast_ref::<gtk::TextBuffer>(),
            doc.view.upcast_ref::<gtk::TextView>(),
            &doc.match_tag,
            &doc.active_tag,
            !doc.is_loading() && doc.blocked_reason().is_none(),
        );
        // A big file still loading can't be edited in the buffer yet, but
        // Replace All can rewrite the file itself (Ctrl+Z undoes it).
        self.inner
            .find_bar
            .set_deferred_replace(doc.is_loading() && doc.blocked_reason().is_none());
    }

    fn confirm_close_tab(&self, doc: Rc<Doc>) {
        let name = file_name(&doc.path);
        let dialog = gtk::AlertDialog::builder()
            .message(format!("Save changes to “{name}”?"))
            .detail("Your changes will be lost if you don't save them.")
            .modal(true)
            .buttons(["Cancel", "Discard", "Save"])
            .cancel_button(0)
            .default_button(2)
            .build();
        let weak = self.weak();
        dialog.choose(
            Some(&self.inner.window),
            gio::Cancellable::NONE,
            move |res| {
                let Some(this) = Self::from_weak(&weak) else {
                    return;
                };
                match res {
                    Ok(1) => this.inner.tabs.close_path(&doc.path),
                    Ok(2) => match doc.save() {
                        Ok(()) => this.inner.tabs.close_path(&doc.path),
                        Err(e) => this.show_error(&e),
                    },
                    _ => {}
                }
            },
        );
    }

    // --- tab context menu (rename / delete on disk) ------------------------

    /// "Rename…" from a tab's right-click menu. Renaming out from under an
    /// unsaved buffer is more surprising than useful, so this just asks for
    /// save-or-discard first instead of trying to carry edits over.
    fn rename_tab(&self, path: &Path) {
        if self
            .inner
            .docs
            .borrow()
            .get(path)
            .is_some_and(|d| d.is_dirty())
        {
            self.show_error("Save or discard changes to this file before renaming it.");
            return;
        }
        let old = path.to_path_buf();
        let current_name = file_name(&old);
        let weak = self.weak();
        prompt_text(
            Some(self.inner.window.upcast_ref::<gtk::Window>()),
            "Rename file",
            &current_name,
            "Rename",
            move |name| {
                if let Some(this) = Self::from_weak(&weak) {
                    this.perform_rename(&old, &name);
                }
            },
        );
    }

    fn perform_rename(&self, old: &Path, new_name: &str) {
        if new_name.contains(std::path::MAIN_SEPARATOR) {
            self.show_error("That's not a valid file name.");
            return;
        }
        let new_path = match old.parent() {
            Some(dir) => dir.join(new_name),
            None => PathBuf::from(new_name),
        };
        if new_path.as_path() == old {
            return;
        }
        if new_path.exists() {
            self.show_error(&format!("“{}” already exists.", file_name(&new_path)));
            return;
        }
        if let Err(e) = std::fs::rename(old, &new_path) {
            self.show_error(&format!("Couldn't rename “{}”: {e}", file_name(old)));
            return;
        }
        // No unsaved changes to carry over (checked before the prompt was
        // shown), so the simplest correct thing is to close the old tab and
        // open the new path fresh in the same position — this reuses all the normal doc/stack/
        // session bookkeeping instead of duplicating it here.
        self.inner.tabs.replace(old, &new_path);
        self.persist_session();
    }

    /// "Delete file…" from a tab's right-click menu: confirm, then delete
    /// unconditionally — any unsaved changes are moot once the file is gone.
    fn delete_tab(&self, path: &Path) {
        let name = file_name(path);
        let path = path.to_path_buf();
        let weak = self.weak();
        confirm(
            Some(self.inner.window.upcast_ref::<gtk::Window>()),
            &format!("Delete “{name}”?"),
            "This permanently deletes the file from disk. This can't be undone.",
            "Delete",
            move || {
                if let Some(this) = Self::from_weak(&weak) {
                    this.perform_delete(&path);
                }
            },
        );
    }

    fn perform_delete(&self, path: &Path) {
        if let Err(e) = std::fs::remove_file(path) {
            self.show_error(&format!("Couldn't delete “{}”: {e}", file_name(path)));
            return;
        }
        self.inner.tabs.close_path(path);
    }

    // --- actions ----------------------------------------------------------

    fn open_dialog(&self) {
        let dialog = gtk::FileDialog::builder()
            .title("Open files")
            .modal(true)
            .build();
        let weak = self.weak();
        dialog.open_multiple(
            Some(&self.inner.window),
            gio::Cancellable::NONE,
            move |res| {
                let (Ok(list), Some(this)) = (res, Self::from_weak(&weak)) else {
                    return;
                };
                let mut paths = Vec::new();
                for i in 0..list.n_items() {
                    if let Some(file) = list.item(i).and_then(|o| o.downcast::<gio::File>().ok()) {
                        if let Some(p) = file.path() {
                            paths.push(p);
                        }
                    }
                }
                this.open_paths(&paths);
            },
        );
    }

    fn save_active(&self) {
        if let Some(doc) = self.active_doc() {
            if let Err(e) = doc.save() {
                self.show_error(&e);
            }
        }
    }

    fn save_all(&self) {
        let docs: Vec<Rc<Doc>> = self.inner.docs.borrow().values().cloned().collect();
        for doc in docs.into_iter().filter(|d| d.is_dirty()) {
            if let Err(e) = doc.save() {
                self.show_error(&e);
            }
        }
    }

    fn show_error(&self, msg: &str) {
        gtk::AlertDialog::builder()
            .message("Aletheia Text Editor")
            .detail(msg)
            .modal(true)
            .buttons(["OK"])
            .build()
            .choose(Some(&self.inner.window), gio::Cancellable::NONE, |_| {});
    }

    fn goto_prompt(&self) {
        let weak = self.weak();
        prompt_text(
            Some(self.inner.window.upcast_ref::<gtk::Window>()),
            "Go to line (e.g. 1200) or position (e.g. 75%)",
            "",
            "Go",
            move |text| {
                let Some(this) = Self::from_weak(&weak) else {
                    return;
                };
                let Some(doc) = this.active_doc() else {
                    return;
                };
                if let Some(jump) = parse_jump(&text) {
                    doc.goto(jump);
                    doc.focus();
                }
            },
        );
    }

    /// Should Ctrl+Z (`redo == false`) / Ctrl+Shift+Z / Ctrl+Y undo or redo a
    /// whole-file replace? Not when focus is in the find/replace fields.
    fn disk_swap_ready(&self, redo: bool) -> bool {
        let Some(doc) = self.active_doc() else {
            return false;
        };
        let in_doc = gtk::prelude::GtkWindowExt::focus(&self.inner.window).is_some_and(|w| {
            w.is_ancestor(&doc.widget) || w == *doc.widget.upcast_ref::<gtk::Widget>()
        });
        in_doc && doc.disk_undo_ready(redo)
    }

    fn zoom(&self, steps: i32, reset: bool) {
        let mut c = self.inner.cfg.borrow_mut();
        if reset {
            c.reset_zoom();
        } else {
            c.zoom_by(steps);
        }
        style::apply_ui(&c);
        c.save();
    }

    // --- status bar ---------------------------------------------------------

    fn active_checker(&self) -> Option<Rc<Checker>> {
        let path = self.inner.tabs.active_path()?;
        self.inner.checkers.borrow().get(&path).cloned()
    }

    fn update_check_status(&self) {
        let button = &self.inner.check_button;
        match self.active_checker().and_then(|c| c.summary()) {
            Some((label, tooltip)) => {
                button.set_label(&label);
                button.set_tooltip_text(Some(&tooltip));
                button.set_visible(true);
            }
            None => button.set_visible(false),
        }
    }

    fn update_status(&self) {
        self.update_check_status();
        let Some(doc) = self.active_doc() else {
            self.inner.pos_label.set_label("");
            self.inner.lang_label.set_label("");
            self.inner.msg_label.set_label("");
            return;
        };
        if doc.is_viewing() {
            self.inner
                .pos_label
                .set_label(&format!("{} lines", group(doc.total_lines())));
        } else {
            let (line, col) = doc.cursor_pos();
            self.inner.pos_label.set_label(&format!(
                "Ln {}, Col {}  ·  {} lines",
                group(line),
                col,
                group(doc.total_lines())
            ));
        }
        self.inner.lang_label.set_label(&doc.language_name());
        self.inner
            .msg_label
            .set_label(&doc.status_text().unwrap_or_default());
    }

    // --- session --------------------------------------------------------------

    fn persist_session(&self) {
        let (paths, active) = self.inner.tabs.snapshot();
        let tabs = {
            let docs = self.inner.docs.borrow();
            let saved = self.inner.session.borrow();
            paths
                .into_iter()
                .map(|path| {
                    let (cursor_line, top_line) = match docs.get(&path) {
                        Some(d) => d.saved_position(),
                        None => saved.position_of(&path),
                    };
                    let edit = match docs.get(&path) {
                        Some(d) => d.is_markdown() && !d.wants_view(),
                        None => saved.edit_of(&path),
                    };
                    let hidden_ranges = match docs.get(&path) {
                        Some(d) => d.hidden_ranges(),
                        None => saved.hidden_ranges_of(&path),
                    };
                    TabState {
                        path,
                        cursor_line,
                        top_line,
                        edit,
                        hidden_ranges,
                    }
                })
                .collect()
        };
        let w = &self.inner.window;
        let fullscreen = w.is_fullscreen();
        let session = Session {
            tabs,
            active,
            width: if w.is_maximized() || fullscreen {
                self.inner.session.borrow().width
            } else {
                Some(w.width())
            },
            height: if w.is_maximized() || fullscreen {
                self.inner.session.borrow().height
            } else {
                Some(w.height())
            },
            maximized: w.is_maximized(),
        };
        session.save_if_changed(&mut self.inner.last_saved.borrow_mut());
    }

    // --- window & keys --------------------------------------------------------

    fn wire_window(&self) {
        let weak = self.weak();
        self.inner.check_button.connect_clicked(move |_| {
            if let Some(checker) = Self::from_weak(&weak).and_then(|t| t.active_checker()) {
                checker.goto_next();
            }
        });

        let weak = self.weak();
        self.inner.window.connect_close_request(move |_| {
            let Some(this) = Self::from_weak(&weak) else {
                return glib::Propagation::Proceed;
            };
            this.persist_session();
            if this.inner.quitting.get() {
                return glib::Propagation::Proceed;
            }
            let dirty: Vec<Rc<Doc>> = this
                .inner
                .docs
                .borrow()
                .values()
                .filter(|d| d.is_dirty())
                .cloned()
                .collect();
            if dirty.is_empty() {
                return glib::Propagation::Proceed;
            }
            let dialog = gtk::AlertDialog::builder()
                .message("Save changes before closing?")
                .detail(format!(
                    "{} file{} with unsaved changes.",
                    dirty.len(),
                    if dirty.len() == 1 { " has" } else { "s have" }
                ))
                .modal(true)
                .buttons(["Cancel", "Discard", "Save all"])
                .cancel_button(0)
                .default_button(2)
                .build();
            let weak2 = weak.clone();
            dialog.choose(
                Some(&this.inner.window),
                gio::Cancellable::NONE,
                move |res| {
                    let Some(this) = Self::from_weak(&weak2) else {
                        return;
                    };
                    match res {
                        Ok(1) => {}
                        Ok(2) => {
                            let mut failed = false;
                            for d in &dirty {
                                if let Err(e) = d.save() {
                                    this.show_error(&e);
                                    failed = true;
                                    break;
                                }
                            }
                            if failed {
                                return;
                            }
                        }
                        _ => return,
                    }
                    this.inner.quitting.set(true);
                    this.inner.window.close();
                },
            );
            glib::Propagation::Stop
        });

        // Caret/scroll positions change without any tab event: write them out
        // every few seconds (a no-op when nothing changed).
        let weak = self.weak();
        glib::timeout_add_seconds_local(SESSION_SAVE_SECS, move || match Self::from_weak(&weak) {
            Some(this) => {
                this.persist_session();
                glib::ControlFlow::Continue
            }
            None => glib::ControlFlow::Break,
        });
    }

    /// Set body + heading alignment (Justify keeps headings left), save it
    /// to `ui.conf` like Settings does, and apply it to every open
    /// rendered Markdown tab.
    fn set_alignment(&self, align: crate::config::TextAlign) {
        let ui = {
            let mut cfg = self.inner.cfg.borrow_mut();
            cfg.text_align = align;
            cfg.heading_align = match align {
                crate::config::TextAlign::Justify => crate::config::TextAlign::Left,
                a => a,
            };
            cfg.save();
            cfg.clone()
        };
        for doc in self.inner.docs.borrow().values() {
            if let Some(p) = doc.preview() {
                p.apply_alignment(&ui);
            }
        }
    }

    fn wire_keys(&self) {
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        let weak = self.weak();
        keys.connect_key_pressed(move |_, key, _, mods| {
            use gdk::Key;
            let Some(this) = Self::from_weak(&weak) else {
                return glib::Propagation::Proceed;
            };
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
            let inner = &this.inner;
            let alt = mods.contains(gdk::ModifierType::ALT_MASK);

            // Typing, Esc, Home and End belong to the file list while it's up.
            if inner.tabs.list_is_open() {
                return glib::Propagation::Proceed;
            }

            // Markdown source editor: the same formatting keys as the notes
            // editor (bold, italic, underline, headings, lists, …). Handled
            // here, ahead of the window shortcuts, so e.g. Ctrl+Shift+H
            // formats instead of opening Replace.
            if let Some(d) = this.active_doc() {
                if d.is_markdown() && !d.is_viewing() && !d.is_loading() && d.view.has_focus() {
                    let buf = d.buffer.upcast_ref::<gtk::TextBuffer>();
                    let view = d.view.upcast_ref::<gtk::TextView>();
                    if crate::editor::mdkeys::handle_key(buf, view, key, mods) {
                        return glib::Propagation::Stop;
                    }
                }
                // Rendered Markdown: Ctrl+Alt+L / E / R / J = left / centre /
                // right / justify (shared with Settings → General).
                if d.is_viewing() && ctrl && alt && !shift {
                    let align = match key {
                        Key::l | Key::L => Some(crate::config::TextAlign::Left),
                        Key::e | Key::E => Some(crate::config::TextAlign::Center),
                        Key::r | Key::R => Some(crate::config::TextAlign::Right),
                        Key::j | Key::J => Some(crate::config::TextAlign::Justify),
                        _ => None,
                    };
                    if let Some(a) = align {
                        this.set_alignment(a);
                        return glib::Propagation::Stop;
                    }
                }
            }
            match key {
                Key::o | Key::O if ctrl => this.open_dialog(),
                Key::s | Key::S if ctrl && shift => this.save_all(),
                Key::s | Key::S if ctrl => this.save_active(),
                Key::w | Key::W if ctrl => inner.tabs.request_close_active(),
                Key::Tab if ctrl => inner.tabs.cycle(true),
                Key::ISO_Left_Tab if ctrl => inner.tabs.cycle(false),
                Key::Page_Down if ctrl => inner.tabs.cycle(true),
                Key::Page_Up if ctrl => inner.tabs.cycle(false),
                Key::g | Key::G if ctrl => this.goto_prompt(),
                // Undo / redo of a whole-file Replace All (only when the text
                // view has focus and its own history has nothing left).
                Key::z | Key::Z if ctrl && this.disk_swap_ready(shift) => {
                    if let Some(d) = this.active_doc() {
                        d.disk_swap();
                    }
                }
                Key::y | Key::Y if ctrl && this.disk_swap_ready(true) => {
                    if let Some(d) = this.active_doc() {
                        d.disk_swap();
                    }
                }
                // Markdown: rendered view <-> coloured source.
                Key::e | Key::E if ctrl && this.active_doc().is_some_and(|d| d.is_markdown()) => {
                    if let Some(d) = this.active_doc() {
                        d.toggle_mode();
                        d.focus();
                    }
                }
                Key::f | Key::F if ctrl => {
                    if this.active_doc().is_some() {
                        this.point_find_bar_at_active();
                        inner.find_bar.open(false);
                    }
                }
                Key::h | Key::H if ctrl => {
                    if this.active_doc().is_some() {
                        this.point_find_bar_at_active();
                        inner.find_bar.open(true);
                    }
                }
                Key::Escape if inner.find_bar.is_open() => {
                    inner.find_bar.close();
                    if let Some(d) = this.active_doc() {
                        d.focus();
                    }
                }
                // Esc in a Markdown source editor goes back to the rendered view.
                Key::Escape
                    if this
                        .active_doc()
                        .is_some_and(|d| d.is_markdown() && !d.is_viewing() && !d.is_loading()) =>
                {
                    if let Some(d) = this.active_doc() {
                        d.set_view_wanted(true);
                        d.focus();
                    }
                }
                Key::F11 => inner.window.set_fullscreened(!inner.window.is_fullscreen()),
                // Rendered view: Home/End jump to the top/bottom of the document.
                Key::Home | Key::End
                    if !inner.find_bar.is_open()
                        && this.active_doc().is_some_and(|d| d.is_viewing()) =>
                {
                    if let Some(d) = this.active_doc() {
                        d.jump_to_edge(key == Key::End);
                    }
                }
                // The real end of a still-loading file isn't in the buffer
                // yet: jump to it through the loader instead.
                Key::End if ctrl => match this.active_doc() {
                    Some(d) if d.is_loading() => d.goto(Jump::Fraction(1.0)),
                    _ => return glib::Propagation::Proceed,
                },
                Key::plus | Key::equal | Key::KP_Add if ctrl => this.zoom(1, false),
                Key::minus | Key::KP_Subtract if ctrl => this.zoom(-1, false),
                Key::_0 | Key::KP_0 if ctrl => this.zoom(0, true),
                // The text editor runs as its own GTK application, so the
                // main notes window's "app.shortcuts" accel (Ctrl+/) never
                // reaches it. Give it its own, pointed at the same
                // state-free shortcuts page.
                Key::slash | Key::question if ctrl => this.open_shortcuts(),
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
        self.inner.window.add_controller(keys);
    }

    /// Open (or raise) a small "Keyboard shortcuts" window. Self-contained:
    /// `shortcuts::build_page()` needs no app state, so this is just a
    /// window around it.
    fn open_shortcuts(&self) {
        thread_local! {
            static OPEN: RefCell<Option<gtk::Window>> = const { RefCell::new(None) };
        }
        if let Some(w) = OPEN.with(|o| o.borrow().clone()) {
            w.present();
            return;
        }
        let win = gtk::Window::builder()
            .title("Keyboard shortcuts")
            .transient_for(&self.inner.window)
            .default_width(640)
            .default_height(640)
            .css_classes(["al-settings"])
            .build();
        win.set_child(Some(&crate::shortcuts::build_page()));
        win.connect_close_request(|w| {
            OPEN.with(|o| o.borrow_mut().take());
            w.destroy();
            glib::Propagation::Stop
        });
        OPEN.with(|o| *o.borrow_mut() = Some(win.clone()));
        win.present();
    }
}

/// `"1200"` / `"1200:5"` → that line; `"75%"` → three quarters of the way.
fn parse_jump(text: &str) -> Option<Jump> {
    let t = text.trim();
    if let Some(p) = t.strip_suffix('%') {
        let pct: f64 = p.trim().parse().ok()?;
        return Some(Jump::Fraction((pct / 100.0).clamp(0.0, 1.0)));
    }
    let line: usize = t.split(':').next()?.trim().replace(',', "").parse().ok()?;
    let line = line.saturating_sub(1);
    Some(Jump::Line {
        cursor: line,
        top: line,
    })
}

fn file_name(p: &Path) -> String {
    p.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| p.display().to_string())
}

/// 1234567 → "1,234,567".
fn group(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i) % 3 == 0 {
            out.push(',');
        }
        out.push(c);
    }
    out
}

fn status_label(expand: bool) -> gtk::Label {
    gtk::Label::builder()
        .halign(if expand {
            gtk::Align::Start
        } else {
            gtk::Align::End
        })
        .hexpand(expand)
        .css_classes(["al-textedit-status-label"])
        .build()
}

fn empty_page() -> (gtk::Box, gtk::Button) {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    page.set_valign(gtk::Align::Center);
    page.set_halign(gtk::Align::Center);
    page.append(
        &gtk::Label::builder()
            .label("No file open")
            .css_classes(["al-empty-title"])
            .build(),
    );
    page.append(
        &gtk::Label::builder()
            .label("Press Ctrl+O to open a file.")
            .css_classes(["al-empty-hint"])
            .build(),
    );
    let btn = gtk::Button::builder()
        .label("Open file…")
        .halign(gtk::Align::Center)
        .build();
    page.append(&btn);
    (page, btn)
}

/// Make the generated GtkSourceView scheme (colours from the app palette)
/// available and return it.
fn load_scheme(cfg: &UiConfig) -> Option<sourceview5::StyleScheme> {
    use aletheia_render_gtk::{scheme, ThemeKind};
    let kind = ThemeKind::from_name(&cfg.theme_name);
    let id = kind.as_str();
    let mgr = sourceview5::StyleSchemeManager::default();
    if let Some(dir) = scheme::schemes_dir().to_str() {
        mgr.append_search_path(dir);
    }
    mgr.force_rescan();
    let found = mgr.scheme(id);
    if found.is_none() {
        log::warn!("GtkSourceView scheme `{id}` not found; using the default colours");
    }
    found
}
