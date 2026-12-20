//! The secret vault: a separate window with its own passphrase prompt and
//! end-to-end encrypted notes (see [`crypto`] for the scheme).
//!
//! Opened by clicking the app logo in the top bar. Every time the window is
//! opened (or the vault re-locks) the passphrase is required again. The
//! vault locks itself when the window closes, after 5 minutes without input,
//! or when you press **Lock**. The passphrase is never stored; it is wiped
//! from the entry as soon as it has been used, and the derived key is wiped
//! from memory on lock.
//!
//! Key derivation is deliberately slow (Argon2id), so it runs on a worker
//! thread; failed attempts are additionally throttled with growing delays.
//!
//! Each note has a **Preview** toggle next to its title that renders the
//! body as Markdown through the same `aletheia-render-gtk` engine the main
//! note editor uses (headings, lists, tables, resizable images, ...) —
//! not a second, lesser renderer just for the vault. A note always opens
//! in the editable source view; preview is a per-note toggle, and the
//! rendered buffer is cleared along with everything else on lock.

mod crypto;

use crate::editor::update_image_attrs_in_source;
use aletheia_render_gtk::{MarkdownBuffer, Theme};
use crypto::{exists, vault_path, Vault, VaultNote, MIN_PASSPHRASE_CHARS};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use zeroize::Zeroizing;

const IDLE_LOCK: Duration = Duration::from_secs(300);
const SAVE_DEBOUNCE_MS: u64 = 700;

thread_local! {
    static OPEN: RefCell<Option<gtk::Window>> = const { RefCell::new(None) };
}

struct Ui {
    win: gtk::Window,
    stack: gtk::Stack,
    // unlock page
    pass: gtk::PasswordEntry,
    confirm: gtk::PasswordEntry,
    heading: gtk::Label,
    sub: gtk::Label,
    error: gtk::Label,
    unlock_btn: gtk::Button,
    // main page
    main: gtk::Box,
    list: gtk::ListBox,
    editor_stack: gtk::Stack,
    title: gtk::Entry,
    body: gtk::TextView,
    body_stack: gtk::Stack,
    view_toggle: gtk::Button,
    preview: MarkdownBuffer,
    preview_view: gtk::TextView,
    status: gtk::Label,
    // state
    vault: RefCell<Option<Vault>>,
    current: RefCell<Option<String>>,
    preview_mode: Cell<bool>,
    dirty: Cell<bool>,
    loading: Cell<bool>,
    busy: Cell<bool>,
    closed: Cell<bool>,
    fails: Cell<u32>,
    locked_until: Cell<Option<Instant>>,
    last_activity: Cell<Instant>,
    save_source: RefCell<Option<glib::SourceId>>,
}

/// Open (or raise) the vault window. Always starts locked.
pub fn open(parent: &gtk::Window) {
    if let Some(w) = OPEN.with(|o| o.borrow().clone()) {
        w.present();
        return;
    }
    let win = gtk::Window::builder()
        .title("Vault")
        .transient_for(parent)
        .default_width(980)
        .default_height(680)
        .css_classes(["al-settings", "al-vault"])
        .build();

    // ---- unlock page ---------------------------------------------------------
    let heading = gtk::Label::builder()
        .css_classes(["al-vault-heading"])
        .build();
    let sub = gtk::Label::builder()
        .css_classes(["al-settings-sub"])
        .wrap(true)
        .justify(gtk::Justification::Center)
        .max_width_chars(44)
        .build();
    let pass = gtk::PasswordEntry::builder()
        .placeholder_text("Passphrase")
        .show_peek_icon(true)
        .width_request(300)
        .build();
    let confirm = gtk::PasswordEntry::builder()
        .placeholder_text("Repeat passphrase")
        .show_peek_icon(true)
        .width_request(300)
        .build();
    let error = gtk::Label::builder()
        .css_classes(["al-vault-error"])
        .wrap(true)
        .max_width_chars(44)
        .justify(gtk::Justification::Center)
        .build();
    let unlock_btn = gtk::Button::builder()
        .css_classes(["al-new-note-button"])
        .halign(gtk::Align::Center)
        .build();
    let lock_icon = gtk::Label::builder()
        .label("🔒︎")
        .css_classes(["al-vault-glyph"])
        .build();
    let unlock_col = gtk::Box::new(gtk::Orientation::Vertical, 12);
    unlock_col.set_halign(gtk::Align::Center);
    unlock_col.set_valign(gtk::Align::Center);
    for w in [
        lock_icon.upcast_ref::<gtk::Widget>(),
        heading.upcast_ref(),
        sub.upcast_ref(),
        pass.upcast_ref(),
        confirm.upcast_ref(),
        error.upcast_ref(),
        unlock_btn.upcast_ref(),
    ] {
        unlock_col.append(w);
    }

    // ---- main page -------------------------------------------------------------
    let list = gtk::ListBox::new();
    list.set_selection_mode(gtk::SelectionMode::Single);
    list.add_css_class("al-vault-list");
    let new_btn = gtk::Button::with_label("New");
    new_btn.add_css_class("al-plain");
    let lock_btn = gtk::Button::with_label("Lock");
    lock_btn.add_css_class("al-plain");
    let side_head = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    side_head.add_css_class("al-vault-side-head");
    side_head.append(
        &gtk::Label::builder()
            .label("Vault")
            .halign(gtk::Align::Start)
            .hexpand(true)
            .css_classes(["al-vault-side-title"])
            .build(),
    );
    side_head.append(&new_btn);
    side_head.append(&lock_btn);
    let list_scroll = gtk::ScrolledWindow::builder()
        .child(&list)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let change_btn = gtk::Button::with_label("Change passphrase");
    change_btn.add_css_class("al-plain");
    change_btn.set_margin_start(12);
    change_btn.set_margin_end(12);
    change_btn.set_margin_bottom(12);
    let side = gtk::Box::new(gtk::Orientation::Vertical, 0);
    side.set_width_request(270);
    side.append(&side_head);
    side.append(&list_scroll);
    side.append(&change_btn);

    let title = gtk::Entry::builder()
        .placeholder_text("Title")
        .hexpand(true)
        .css_classes(["al-vault-title-entry"])
        .build();
    let view_toggle = gtk::Button::builder()
        .css_classes(["al-view-mode-pill"])
        .label("Preview")
        .tooltip_text("Switch between editing and the rendered Markdown preview")
        .build();
    let title_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    title_row.append(&title);
    title_row.append(&view_toggle);
    let body = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(24)
        .right_margin(24)
        .top_margin(12)
        .bottom_margin(24)
        .pixels_below_lines(4)
        .css_classes(["al-vault-body"])
        .build();
    let body_scroll = gtk::ScrolledWindow::builder()
        .child(&body)
        .vexpand(true)
        .build();
    // The rendered Markdown view: the same `aletheia-render-gtk` engine the
    // main note editor uses, so vault notes get identical formatting
    // (headings, lists, tables, resizable images, ...) rather than a
    // second, lesser renderer just for the vault.
    let preview = MarkdownBuffer::new(Theme::dark());
    let preview_view = gtk::TextView::builder()
        .buffer(preview.buffer())
        .editable(false)
        .cursor_visible(false)
        .wrap_mode(gtk::WrapMode::WordChar)
        .left_margin(24)
        .right_margin(24)
        .top_margin(12)
        .bottom_margin(24)
        .pixels_below_lines(4)
        .css_classes(["al-vault-body", "al-editor-preview"])
        .build();
    let preview_scroll = gtk::ScrolledWindow::builder()
        .child(&preview_view)
        .vexpand(true)
        .build();
    let body_stack = gtk::Stack::new();
    body_stack.set_vexpand(true);
    body_stack.add_named(&body_scroll, Some("source"));
    body_stack.add_named(&preview_scroll, Some("preview"));
    body_stack.set_visible_child_name("source");
    let status = gtk::Label::builder()
        .halign(gtk::Align::Start)
        .hexpand(true)
        .css_classes(["al-settings-sub"])
        .build();
    let delete_btn = gtk::Button::with_label("Delete note");
    delete_btn.add_css_class("al-plain");
    let bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    bar.add_css_class("al-vault-bar");
    bar.append(&status);
    bar.append(&delete_btn);
    let editor = gtk::Box::new(gtk::Orientation::Vertical, 0);
    editor.append(&title_row);
    editor.append(&body_stack);
    editor.append(&bar);
    let empty = gtk::Label::builder()
        .label("Nothing selected.\nCreate a note with “New”.")
        .justify(gtk::Justification::Center)
        .css_classes(["al-empty-hint"])
        .valign(gtk::Align::Center)
        .build();
    let editor_stack = gtk::Stack::new();
    editor_stack.set_hexpand(true);
    editor_stack.add_named(&empty, Some("empty"));
    editor_stack.add_named(&editor, Some("editor"));

    let main = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    main.append(&side);
    main.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    main.append(&editor_stack);

    let stack = gtk::Stack::new();
    stack.set_transition_type(gtk::StackTransitionType::Crossfade);
    stack.add_named(&unlock_col, Some("unlock"));
    stack.add_named(&main, Some("main"));
    win.set_child(Some(&stack));

    let ui = Rc::new(Ui {
        win: win.clone(),
        stack,
        pass,
        confirm,
        heading,
        sub,
        error,
        unlock_btn,
        main,
        list,
        editor_stack,
        title,
        body,
        body_stack,
        view_toggle,
        preview,
        preview_view,
        status,
        vault: RefCell::new(None),
        current: RefCell::new(None),
        preview_mode: Cell::new(false),
        dirty: Cell::new(false),
        loading: Cell::new(false),
        busy: Cell::new(false),
        closed: Cell::new(false),
        fails: Cell::new(0),
        locked_until: Cell::new(None),
        last_activity: Cell::new(Instant::now()),
        save_source: RefCell::new(None),
    });
    ui.show_unlock();

    // The renderer needs the concrete TextView to attach table/image child
    // widgets to GtkTextBuffer anchors (same as the main note editor).
    ui.preview.set_view(&ui.preview_view);
    // Weak: the resize handler is stored on `ui.preview`, which `ui` itself
    // owns, so a strong `ui` capture here would be a reference cycle.
    {
        let weak = Rc::downgrade(&ui);
        ui.preview
            .set_image_resize_handler(move |src, alt, width, offset| {
                if let Some(ui) = weak.upgrade() {
                    ui.persist_image_attrs(&src, &alt, width, offset);
                }
            });
    }
    {
        let ui2 = ui.clone();
        ui.view_toggle
            .connect_clicked(move |_| ui2.toggle_preview());
    }

    // ---- signals -----------------------------------------------------------------
    {
        let ui2 = ui.clone();
        ui.pass.connect_activate(move |_| {
            if ui2.confirm.is_visible() {
                ui2.confirm.grab_focus();
            } else {
                ui2.attempt();
            }
        });
        let ui2 = ui.clone();
        ui.confirm.connect_activate(move |_| ui2.attempt());
        let ui2 = ui.clone();
        ui.unlock_btn.connect_clicked(move |_| ui2.attempt());
    }
    {
        let ui2 = ui.clone();
        lock_btn.connect_clicked(move |_| ui2.lock());
        let ui2 = ui.clone();
        new_btn.connect_clicked(move |_| ui2.new_note());
        let ui2 = ui.clone();
        delete_btn.connect_clicked(move |_| ui2.confirm_delete());
        let ui2 = ui.clone();
        change_btn.connect_clicked(move |_| ui2.change_passphrase_dialog());
    }
    {
        let ui2 = ui.clone();
        ui.list.connect_row_selected(move |_, row| {
            if ui2.loading.get() {
                return;
            }
            if let Some(row) = row {
                ui2.load_note(&row.widget_name());
            }
        });
        let ui2 = ui.clone();
        ui.title.connect_changed(move |_| ui2.edited());
        let ui2 = ui.clone();
        ui.body.buffer().connect_changed(move |_| ui2.edited());
    }
    // Any interaction counts as activity (resets the idle auto-lock).
    {
        let key = gtk::EventControllerKey::new();
        key.set_propagation_phase(gtk::PropagationPhase::Capture);
        let ui2 = ui.clone();
        key.connect_key_pressed(move |_, _, _, _| {
            ui2.last_activity.set(Instant::now());
            glib::Propagation::Proceed
        });
        win.add_controller(key);
        let click = gtk::GestureClick::new();
        click.set_propagation_phase(gtk::PropagationPhase::Capture);
        let ui2 = ui.clone();
        click.connect_pressed(move |_, _, _, _| ui2.last_activity.set(Instant::now()));
        win.add_controller(click);
    }
    {
        let weak = Rc::downgrade(&ui);
        glib::timeout_add_seconds_local(10, move || {
            let Some(ui) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if ui.closed.get() {
                return glib::ControlFlow::Break;
            }
            if ui.vault.borrow().is_some() && ui.last_activity.get().elapsed() > IDLE_LOCK {
                ui.lock();
            }
            glib::ControlFlow::Continue
        });
    }
    {
        let ui2 = ui.clone();
        win.connect_close_request(move |w| {
            ui2.closed.set(true);
            ui2.lock();
            OPEN.with(|o| o.borrow_mut().take());
            w.destroy();
            glib::Propagation::Stop
        });
    }
    OPEN.with(|o| *o.borrow_mut() = Some(win.clone()));
    win.present();
    ui.pass.grab_focus();
}

impl Ui {
    // ---- unlock page ---------------------------------------------------------------
    fn show_unlock(&self) {
        let creating = !exists(&vault_path());
        self.confirm.set_visible(creating);
        self.heading.set_label(if creating {
            "Create your vault"
        } else {
            "Vault is locked"
        });
        self.sub.set_label(if creating {
            "Choose a long passphrase. It is never stored and cannot be recovered: if you forget it, the notes are gone."
        } else {
            "Enter your passphrase to open the encrypted notes."
        });
        self.unlock_btn
            .set_label(if creating { "Create vault" } else { "Unlock" });
        self.unlock_btn.set_sensitive(true);
        self.pass.set_text("");
        self.confirm.set_text("");
        self.error.set_label("");
        self.stack.set_visible_child_name("unlock");
        self.pass.grab_focus();
    }

    fn fail(&self, msg: &str) {
        self.error.set_label(msg);
        self.unlock_btn.set_sensitive(true);
        self.busy.set(false);
    }

    fn attempt(self: &Rc<Self>) {
        if self.busy.get() {
            return;
        }
        if let Some(t) = self.locked_until.get() {
            let left = t.saturating_duration_since(Instant::now()).as_secs() + 1;
            if left > 0 && Instant::now() < t {
                self.error
                    .set_label(&format!("Too many attempts. Try again in {left}s."));
                return;
            }
        }
        let path = vault_path();
        let creating = !exists(&path);
        let pw = Zeroizing::new(self.pass.text().to_string());
        if pw.is_empty() {
            return;
        }
        if creating {
            if pw.chars().count() < MIN_PASSPHRASE_CHARS {
                self.error.set_label(&format!(
                    "Use at least {MIN_PASSPHRASE_CHARS} characters. A few random words work well."
                ));
                return;
            }
            if *pw != self.confirm.text().as_str() {
                self.error.set_label("The two passphrases don't match.");
                return;
            }
        }
        self.busy.set(true);
        self.error.set_label("");
        self.unlock_btn.set_sensitive(false);
        self.unlock_btn.set_label("Working…");
        // Wipe the entries right away; `pw` is the only copy left.
        self.pass.set_text("");
        self.confirm.set_text("");

        let ui = self.clone();
        glib::spawn_future_local(async move {
            let result = gio::spawn_blocking(move || {
                if creating {
                    Vault::create(&path, &pw)
                } else {
                    Vault::unlock(&path, &pw)
                }
            })
            .await;
            ui.unlock_btn
                .set_label(if creating { "Create vault" } else { "Unlock" });
            if ui.closed.get() {
                return;
            }
            match result {
                Ok(Ok(vault)) => {
                    ui.fails.set(0);
                    ui.locked_until.set(None);
                    *ui.vault.borrow_mut() = Some(vault);
                    ui.busy.set(false);
                    ui.last_activity.set(Instant::now());
                    ui.show_main();
                }
                Ok(Err(e)) => {
                    let n = ui.fails.get() + 1;
                    ui.fails.set(n);
                    let delay = (1u64 << n.min(5)).min(30);
                    ui.locked_until
                        .set(Some(Instant::now() + Duration::from_secs(delay)));
                    ui.fail(&e.to_string());
                    ui.pass.grab_focus();
                }
                Err(_) => ui.fail("Unlock failed unexpectedly."),
            }
        });
    }

    // ---- main page -------------------------------------------------------------------
    fn show_main(self: &Rc<Self>) {
        self.stack.set_visible_child_name("main");
        self.rebuild_list(None);
        let first = self
            .vault
            .borrow()
            .as_ref()
            .and_then(|v| sorted(v).first().map(|n| n.id.clone()));
        match first {
            Some(id) => self.select(&id),
            None => self.show_empty(),
        }
    }

    fn show_empty(&self) {
        *self.current.borrow_mut() = None;
        self.preview_mode.set(false);
        self.body_stack.set_visible_child_name("source");
        self.view_toggle.set_label("Preview");
        self.editor_stack.set_visible_child_name("empty");
    }

    /// Re-create the list rows; keeps `keep` (or the current note) selected.
    fn rebuild_list(&self, keep: Option<&str>) {
        let keep = keep
            .map(str::to_owned)
            .or_else(|| self.current.borrow().clone());
        self.loading.set(true);
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        if let Some(v) = self.vault.borrow().as_ref() {
            for n in sorted(v) {
                let row = gtk::ListBoxRow::new();
                row.set_widget_name(&n.id);
                row.add_css_class("al-vault-row");
                let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
                col.append(
                    &gtk::Label::builder()
                        .label(if n.title.trim().is_empty() {
                            "Untitled"
                        } else {
                            n.title.as_str()
                        })
                        .halign(gtk::Align::Start)
                        .ellipsize(pango::EllipsizeMode::End)
                        .css_classes(["al-note-row-title"])
                        .build(),
                );
                col.append(
                    &gtk::Label::builder()
                        .label(fmt_time(n.modified))
                        .halign(gtk::Align::Start)
                        .css_classes(["al-note-row-time"])
                        .build(),
                );
                row.set_child(Some(&col));
                self.list.append(&row);
                if keep.as_deref() == Some(n.id.as_str()) {
                    self.list.select_row(Some(&row));
                }
            }
        }
        self.loading.set(false);
    }

    fn select(self: &Rc<Self>, id: &str) {
        let mut child = self.list.first_child();
        while let Some(c) = child {
            if c.widget_name() == id {
                if let Some(row) = c.downcast_ref::<gtk::ListBoxRow>() {
                    self.list.select_row(Some(row));
                }
                break;
            }
            child = c.next_sibling();
        }
        self.load_note(id);
    }

    fn load_note(self: &Rc<Self>, id: &str) {
        self.flush();
        let found = self
            .vault
            .borrow()
            .as_ref()
            .and_then(|v| v.notes.iter().find(|n| n.id == id).cloned());
        let Some(note) = found else { return };
        self.loading.set(true);
        *self.current.borrow_mut() = Some(note.id.clone());
        self.title.set_text(&note.title);
        let buf = self.body.buffer();
        // Toggling undo resets the history so earlier notes can't be undone
        // into this one (and plaintext doesn't linger in the undo stack).
        buf.set_enable_undo(false);
        buf.set_text(&note.body);
        buf.set_enable_undo(true);
        self.dirty.set(false);
        self.loading.set(false);
        self.status.set_label("Encrypted");
        self.editor_stack.set_visible_child_name("editor");
        // Always open a note in the editable source view; the rendered
        // preview is a toggle the person opts into per note, not a sticky
        // mode carried over from whatever the previous note was showing.
        self.preview_mode.set(false);
        self.body_stack.set_visible_child_name("source");
        self.view_toggle.set_label("Preview");
    }

    /// Flip between editing the raw Markdown and the rendered preview,
    /// using the same `aletheia-render-gtk` engine as the main note editor.
    fn toggle_preview(self: &Rc<Self>) {
        if self.current.borrow().is_none() {
            return;
        }
        let now_preview = !self.preview_mode.get();
        self.preview_mode.set(now_preview);
        if now_preview {
            self.refresh_preview();
            self.body_stack.set_visible_child_name("preview");
            self.view_toggle.set_label("Edit");
        } else {
            self.body_stack.set_visible_child_name("source");
            self.view_toggle.set_label("Preview");
            self.body.grab_focus();
        }
    }

    /// Re-render the preview from the current (possibly unsaved) body text.
    fn refresh_preview(&self) {
        let buf = self.body.buffer();
        let text = buf.text(&buf.start_iter(), &buf.end_iter(), false);
        self.preview.render(&text);
    }

    /// Write a GUI-selected image width back into the note's Markdown
    /// source, mirroring `EditorPane::persist_image_attrs` in the main
    /// editor: the change goes through `body`'s buffer so it rides the
    /// vault's existing debounced-save path.
    fn persist_image_attrs(self: &Rc<Self>, src: &str, alt: &str, width: u32, offset: i32) {
        let buffer = self.body.buffer();
        let text = buffer
            .text(&buffer.start_iter(), &buffer.end_iter(), false)
            .to_string();
        let Some(updated) = update_image_attrs_in_source(&text, src, alt, width, offset) else {
            return;
        };
        if updated == text {
            return;
        }
        let cursor_offset = buffer.iter_at_mark(&buffer.get_insert()).offset();
        buffer.begin_user_action();
        let mut start = buffer.start_iter();
        let mut end = buffer.end_iter();
        buffer.delete(&mut start, &mut end);
        let mut iter = buffer.start_iter();
        buffer.insert(&mut iter, &updated);
        let cursor = buffer.iter_at_offset(cursor_offset.min(buffer.char_count()));
        buffer.place_cursor(&cursor);
        buffer.end_user_action();
    }

    fn edited(self: &Rc<Self>) {
        if self.loading.get() || self.current.borrow().is_none() {
            return;
        }
        self.dirty.set(true);
        self.status.set_label("Editing…");
        if let Some(src) = self.save_source.borrow_mut().take() {
            src.remove();
        }
        let weak = Rc::downgrade(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(SAVE_DEBOUNCE_MS), move || {
            if let Some(ui) = weak.upgrade() {
                // The source fires once and is consumed.
                ui.save_source.borrow_mut().take();
                ui.flush();
                ui.rebuild_list(None);
                // Keep the rendered preview (if open) in sync — most
                // notably after an image resize drag, which edits `body`'s
                // buffer directly while the preview is what's on screen.
                if ui.preview_mode.get() {
                    ui.refresh_preview();
                }
            }
        });
        *self.save_source.borrow_mut() = Some(id);
    }

    /// Write pending edits into the vault file (encrypting them).
    fn flush(&self) {
        if !self.dirty.get() {
            return;
        }
        if let Some(src) = self.save_source.borrow_mut().take() {
            src.remove();
        }
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let buf = self.body.buffer();
        let text = Zeroizing::new(
            buf.text(&buf.start_iter(), &buf.end_iter(), false)
                .to_string(),
        );
        let title = self.title.text().to_string();
        let mut guard = self.vault.borrow_mut();
        let Some(vault) = guard.as_mut() else { return };
        if let Some(n) = vault.notes.iter_mut().find(|n| n.id == id) {
            n.title = title;
            n.body = text.to_string();
            n.modified = now();
        }
        match vault.save() {
            Ok(()) => {
                self.dirty.set(false);
                self.status.set_label("Encrypted and saved");
            }
            Err(e) => self.status.set_label(&format!("Save failed: {e}")),
        }
    }

    fn new_note(self: &Rc<Self>) {
        self.flush();
        let id = glib::uuid_string_random().to_string();
        {
            let mut guard = self.vault.borrow_mut();
            let Some(vault) = guard.as_mut() else { return };
            vault.notes.push(VaultNote {
                id: id.clone(),
                title: String::new(),
                body: String::new(),
                created: now(),
                modified: now(),
            });
            let _ = vault.save();
        }
        self.rebuild_list(Some(&id));
        self.select(&id);
        self.title.grab_focus();
    }

    fn confirm_delete(self: &Rc<Self>) {
        let Some(id) = self.current.borrow().clone() else {
            return;
        };
        let dialog = gtk::AlertDialog::builder()
            .message("Delete this note?")
            .detail("It is removed from the encrypted vault permanently.")
            .buttons(["Cancel", "Delete"])
            .cancel_button(0)
            .default_button(0)
            .modal(true)
            .build();
        let ui = self.clone();
        dialog.choose(Some(&self.win), gio::Cancellable::NONE, move |res| {
            if !matches!(res, Ok(1)) {
                return;
            }
            ui.dirty.set(false);
            if let Some(v) = ui.vault.borrow_mut().as_mut() {
                v.notes.retain(|n| n.id != id);
                let _ = v.save();
            }
            *ui.current.borrow_mut() = None;
            ui.rebuild_list(None);
            let first = ui
                .vault
                .borrow()
                .as_ref()
                .and_then(|v| sorted(v).first().map(|n| n.id.clone()));
            match first {
                Some(id) => ui.select(&id),
                None => ui.show_empty(),
            }
        });
    }

    /// Save, wipe every trace from the widgets, drop (and zeroize) the key.
    fn lock(self: &Rc<Self>) {
        self.flush();
        if let Some(src) = self.save_source.borrow_mut().take() {
            src.remove();
        }
        self.loading.set(true);
        self.title.set_text("");
        let buf = self.body.buffer();
        buf.set_enable_undo(false);
        buf.set_text("");
        buf.set_enable_undo(true);
        // Plaintext must not linger in the rendered preview buffer either.
        self.preview.render("");
        self.preview_mode.set(false);
        self.body_stack.set_visible_child_name("source");
        self.view_toggle.set_label("Preview");
        while let Some(c) = self.list.first_child() {
            self.list.remove(&c);
        }
        *self.current.borrow_mut() = None;
        *self.vault.borrow_mut() = None; // Drop zeroizes key + note text.
        self.dirty.set(false);
        self.loading.set(false);
        self.editor_stack.set_visible_child_name("empty");
        self.main.set_sensitive(true);
        if !self.closed.get() {
            self.show_unlock();
        }
    }

    fn change_passphrase_dialog(self: &Rc<Self>) {
        let dlg = gtk::Window::builder()
            .title("Change passphrase")
            .transient_for(&self.win)
            .modal(true)
            .resizable(false)
            .css_classes(["al-settings", "al-vault"])
            .build();
        let new1 = gtk::PasswordEntry::builder()
            .placeholder_text("New passphrase")
            .show_peek_icon(true)
            .width_request(320)
            .build();
        let new2 = gtk::PasswordEntry::builder()
            .placeholder_text("Repeat new passphrase")
            .show_peek_icon(true)
            .build();
        let msg = gtk::Label::builder()
            .css_classes(["al-vault-error"])
            .wrap(true)
            .max_width_chars(40)
            .build();
        let go = gtk::Button::with_label("Change passphrase");
        go.add_css_class("al-new-note-button");
        go.set_halign(gtk::Align::End);
        let col = gtk::Box::new(gtk::Orientation::Vertical, 10);
        col.set_margin_top(22);
        col.set_margin_bottom(22);
        col.set_margin_start(22);
        col.set_margin_end(22);
        col.append(
            &gtk::Label::builder()
                .label("Choose a new passphrase")
                .halign(gtk::Align::Start)
                .css_classes(["al-vault-side-title"])
                .build(),
        );
        col.append(&new1);
        col.append(&new2);
        col.append(&msg);
        col.append(&go);
        dlg.set_child(Some(&col));

        let ui = self.clone();
        let dlg2 = dlg.clone();
        let run = move || {
            let pw = Zeroizing::new(new1.text().to_string());
            if pw.chars().count() < MIN_PASSPHRASE_CHARS {
                msg.set_label(&format!("Use at least {MIN_PASSPHRASE_CHARS} characters."));
                return;
            }
            if *pw != new2.text().as_str() {
                msg.set_label("The two passphrases don't match.");
                return;
            }
            new1.set_text("");
            new2.set_text("");
            ui.flush();
            let Some(mut vault) = ui.vault.borrow_mut().take() else {
                return;
            };
            ui.main.set_sensitive(false);
            dlg2.close();
            let ui = ui.clone();
            glib::spawn_future_local(async move {
                let res = gio::spawn_blocking(move || {
                    let r = vault.change_passphrase(&pw);
                    (vault, r)
                })
                .await;
                if let Ok((vault, r)) = res {
                    *ui.vault.borrow_mut() = Some(vault);
                    ui.status.set_label(&match r {
                        Ok(()) => "Passphrase changed".to_string(),
                        Err(e) => format!("Could not change passphrase: {e}"),
                    });
                }
                ui.main.set_sensitive(true);
            });
        };
        let run = Rc::new(run);
        {
            let run = run.clone();
            go.connect_clicked(move |_| run());
        }
        dlg.present();
    }
}

fn sorted(v: &Vault) -> Vec<&VaultNote> {
    let mut notes: Vec<&VaultNote> = v.notes.iter().collect();
    notes.sort_by_key(|note| std::cmp::Reverse(note.modified));
    notes
}

fn now() -> i64 {
    glib::real_time() / 1_000_000
}

fn fmt_time(ts: i64) -> String {
    glib::DateTime::from_unix_local(ts)
        .ok()
        .and_then(|d| d.format("%d %b %Y · %H:%M").ok())
        .map(|s| s.to_string())
        .unwrap_or_default()
}
