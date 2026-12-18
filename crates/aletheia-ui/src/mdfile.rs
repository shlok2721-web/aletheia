//! Stand-alone Markdown file viewer, used when a `.md` file is opened from
//! the file manager / `xdg-open` (see `aletheia-app`'s `connect_open`).
//!
//! Opens fullscreen in rendered view mode and never touches the notes
//! database. `Ctrl+E` flips between the rendered view and a plain-text
//! editor, `Ctrl+S` saves back to the file (it is also saved when leaving
//! edit mode and when the window closes), `F11` toggles fullscreen and
//! `Esc` leaves edit mode, then fullscreen.

use crate::config::UiConfig;
use crate::style;
use aletheia_render_gtk::{MarkdownBuffer, Theme};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

pub fn open_file(app: &gtk::Application, file: &gio::File) {
    let Some(path) = file.path() else {
        log::warn!("cannot open non-local file {}", file.uri());
        return;
    };
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            log::error!("cannot read {}: {e}", path.display());
            return;
        }
    };
    let cfg = Rc::new(RefCell::new(UiConfig::load()));
    style::apply_ui(&cfg.borrow());

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let window = gtk::ApplicationWindow::builder()
        .application(app)
        .title(format!("{name} — Aletheia"))
        .default_width(1000)
        .default_height(760)
        .css_classes(["al-window"])
        .build();

    // Rendered view.
    let preview = MarkdownBuffer::new(Theme::dark_with_accent(&cfg.borrow().accent_panel3));
    let view = gtk::TextView::builder()
        .buffer(preview.buffer())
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
    preview.set_view(&view);
    preview.render(&text);
    let preview = Rc::new(preview);

    // Source editor.
    let source = gtk::TextView::builder()
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(24)
        .bottom_margin(40)
        .left_margin(32)
        .right_margin(32)
        .css_classes(["al-editor-textview", "al-editor-source"])
        .build();
    source.buffer().set_text(&text);

    let stack = gtk::Stack::new();
    stack.add_named(
        &gtk::ScrolledWindow::builder().child(&view).build(),
        Some("view"),
    );
    stack.add_named(
        &gtk::ScrolledWindow::builder().child(&source).build(),
        Some("edit"),
    );
    let pill = gtk::Label::builder()
        .label("Viewing · Ctrl+E to edit")
        .css_classes(["al-view-mode-pill"])
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .margin_top(10)
        .margin_end(18)
        .build();
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&pill);
    window.set_child(Some(&overlay));

    let dirty = Rc::new(Cell::new(false));
    {
        let dirty = dirty.clone();
        source.buffer().connect_changed(move |_| dirty.set(true));
    }
    let body = {
        let b = source.buffer();
        move || b.text(&b.start_iter(), &b.end_iter(), false).to_string()
    };
    let save = {
        let (path, dirty, body) = (path.clone(), dirty.clone(), body.clone());
        Rc::new(move || {
            if dirty.get() {
                match std::fs::write(&path, body()) {
                    Ok(()) => dirty.set(false),
                    Err(e) => log::error!("cannot save {}: {e}", path.display()),
                }
            }
        })
    };
    let set_edit = {
        let (stack, pill, preview, save, body) = (
            stack.clone(),
            pill.clone(),
            preview.clone(),
            save.clone(),
            body.clone(),
        );
        Rc::new(move |edit: bool| {
            if edit {
                stack.set_visible_child_name("edit");
                pill.set_label("Editing · Ctrl+S save · Esc to view");
            } else {
                save();
                preview.render(&body());
                stack.set_visible_child_name("view");
                pill.set_label("Viewing · Ctrl+E to edit");
            }
        })
    };

    // Links in the rendered view open in the default handler.
    let click = gtk::GestureClick::new();
    {
        let (view2, preview) = (view.clone(), preview.clone());
        click.connect_released(move |_, _, x, y| {
            let (bx, by) =
                view2.window_to_buffer_coords(gtk::TextWindowType::Widget, x as i32, y as i32);
            if let Some(iter) = view2.iter_at_location(bx, by) {
                if let Some(href) = preview.href_at_iter(&iter) {
                    let _ =
                        gio::AppInfo::launch_default_for_uri(&href, gio::AppLaunchContext::NONE);
                }
            }
        });
    }
    view.add_controller(click);

    let keys = gtk::EventControllerKey::new();
    keys.set_propagation_phase(gtk::PropagationPhase::Capture);
    {
        let (window, stack, set_edit, save, cfg) = (
            window.clone(),
            stack.clone(),
            set_edit.clone(),
            save.clone(),
            cfg.clone(),
        );
        let has_app_zoom = app.lookup_action("zoom-in").is_some();
        keys.connect_key_pressed(move |_, key, _, mods| {
            use gdk::Key;
            let editing = stack.visible_child_name().as_deref() == Some("edit");
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            match key {
                Key::e | Key::E if ctrl => set_edit(!editing),
                Key::s | Key::S if ctrl => save(),
                Key::F11 => window.set_fullscreened(!window.is_fullscreen()),
                Key::Escape if editing => set_edit(false),
                Key::Escape if window.is_fullscreen() => window.set_fullscreened(false),
                Key::plus | Key::equal | Key::KP_Add | Key::minus | Key::KP_Subtract | Key::_0
                    if ctrl && !has_app_zoom =>
                {
                    let mut c = cfg.borrow_mut();
                    match key {
                        Key::minus | Key::KP_Subtract => c.zoom_by(-1),
                        Key::_0 => c.reset_zoom(),
                        _ => c.zoom_by(1),
                    }
                    style::apply_ui(&c);
                    c.save();
                }
                _ => return glib::Propagation::Proceed,
            }
            glib::Propagation::Stop
        });
    }
    window.add_controller(keys);

    window.connect_close_request(move |_| {
        save();
        glib::Propagation::Proceed
    });
    window.fullscreen();
    window.present();
}
