//! Two tiny modal helpers used by the sidebar: a one-line text prompt
//! (name a new notebook/folder, rename one) and a yes/no confirmation
//! (delete).

use gtk::prelude::*;
use std::rc::Rc;

/// Ask for a single line of text. `on_ok` is only called with a non-empty,
/// trimmed string; Cancel / Esc / an empty name do nothing.
pub fn prompt_text(
    parent: Option<&gtk::Window>,
    title: &str,
    initial: &str,
    ok_label: &str,
    on_ok: impl Fn(String) + 'static,
) {
    let win = gtk::Window::builder()
        .title(title)
        .modal(true)
        .resizable(false)
        .default_width(360)
        .css_classes(["al-dialog"])
        .build();
    if let Some(parent) = parent {
        win.set_transient_for(Some(parent));
    }

    let content = gtk::Box::new(gtk::Orientation::Vertical, 12);
    content.set_margin_top(16);
    content.set_margin_bottom(16);
    content.set_margin_start(16);
    content.set_margin_end(16);

    let heading = gtk::Label::builder()
        .label(title)
        .halign(gtk::Align::Start)
        .css_classes(["al-dialog-title"])
        .build();
    content.append(&heading);

    let entry = gtk::Entry::builder()
        .text(initial)
        .activates_default(true)
        .css_classes(["al-search-entry"])
        .build();
    content.append(&entry);

    let buttons = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    buttons.set_halign(gtk::Align::End);
    let cancel = gtk::Button::with_label("Cancel");
    let ok = gtk::Button::builder()
        .label(ok_label)
        .css_classes(["al-new-note-button"])
        .build();
    buttons.append(&cancel);
    buttons.append(&ok);
    content.append(&buttons);
    win.set_child(Some(&content));
    win.set_default_widget(Some(&ok));

    {
        let win = win.clone();
        cancel.connect_clicked(move |_| win.close());
    }
    {
        let win = win.clone();
        let entry = entry.clone();
        let on_ok = Rc::new(on_ok);
        ok.connect_clicked(move |_| {
            let text = entry.text().trim().to_string();
            if !text.is_empty() {
                on_ok(text);
            }
            win.close();
        });
    }
    {
        let key = gtk::EventControllerKey::new();
        let win2 = win.clone();
        key.connect_key_pressed(move |_, keyval, _, _| {
            if keyval == gdk::Key::Escape {
                win2.close();
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
        win.add_controller(key);
    }

    win.present();
    entry.grab_focus();
    entry.select_region(0, -1);
}

/// Modal "are you sure?" with a Cancel button (the default) and a
/// confirm button labelled `confirm_label`.
pub fn confirm(
    parent: Option<&gtk::Window>,
    message: &str,
    detail: &str,
    confirm_label: &str,
    on_confirm: impl FnOnce() + 'static,
) {
    let dialog = gtk::AlertDialog::builder()
        .message(message)
        .detail(detail)
        .modal(true)
        .buttons(["Cancel", confirm_label])
        .cancel_button(0)
        .default_button(0)
        .build();
    dialog.choose(parent, gio::Cancellable::NONE, move |result| {
        if let Ok(1) = result {
            on_confirm();
        }
    });
}
