//! **Superseded.** `aletheia-app` no longer calls this module: opening a
//! `.md` file (file manager, `xdg-open`, `aletheia notes.md`) now goes to the
//! text-editor window (`crate::texteditor`), which shows Markdown rendered
//! (same `MarkdownBuffer`) and switches to a *coloured* GtkSourceView source
//! editor with Ctrl+E, with tabs, big-file loading and a working replace bar.
//! This file is kept only for reference / as a fallback and can be deleted.
//!
//! Stand-alone Markdown file viewer, used when a `.md` file is opened from
//! the file manager / `xdg-open` (see `aletheia-app`'s `connect_open`).
//!
//! Opens fullscreen in rendered view mode and never touches the notes
//! database. `Ctrl+E` flips between the rendered view and a plain-text
//! editor, `Ctrl+S` saves back to the file (it is also saved when leaving
//! edit mode and when the window closes), `F11` toggles fullscreen and
//! `Esc` leaves edit mode, then fullscreen.
//!
//! The window deliberately shows nothing but the document and a classic,
//! always-visible scrollbar — there is no toolbar/menu chrome here, so
//! everything else (find, replace, and anything formatting-adjacent) is
//! keyboard-driven. `Ctrl+F` opens the find bar (`Ctrl+H` opens it with
//! replace already showing); it hides itself again the moment focus
//! leaves it, e.g. by clicking back into the document.
//!
//! `Home`/`End` jump to the start/end of the document while reading, the
//! same way `PageUp`/`PageDown` already did — handled explicitly here
//! rather than relying on GtkTextView's own cursor-movement bindings,
//! which this window has no use for on a non-editable, cursor-hidden view.

use crate::config::UiConfig;
use crate::style;
use crate::widgets::{add_search_tags, FindBar};
use aletheia_render_gtk::{MarkdownBuffer, Theme};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

/// Scroll a `ScrolledWindow`'s vertical adjustment all the way to the top
/// or bottom — what `Home`/`End` mean in a document viewer.
fn jump_to_edge(scroller: &gtk::ScrolledWindow, to_end: bool) {
    let adj = scroller.vadjustment();
    if to_end {
        adj.set_value(adj.upper() - adj.page_size());
    } else {
        adj.set_value(adj.lower());
    }
}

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
    let (preview_match_tag, preview_active_tag) =
        add_search_tags(preview.buffer(), "al-mdfile-preview-find");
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
    let source_buffer = gtk::TextBuffer::new(None);
    source_buffer.set_text(&text);
    let (source_match_tag, source_active_tag) =
        add_search_tags(&source_buffer, "al-mdfile-source-find");
    let source = gtk::TextView::builder()
        .buffer(&source_buffer)
        .wrap_mode(gtk::WrapMode::WordChar)
        .top_margin(24)
        .bottom_margin(40)
        .left_margin(32)
        .right_margin(32)
        .css_classes(["al-editor-textview", "al-editor-source"])
        .build();

    // Classic, always-on scrollbar rather than GTK4's default fading
    // overlay one: the whole point of this window is "only a scrollbar,
    // everything else is a shortcut", so it needs to actually stay put
    // and be visible rather than appear only on hover/while scrolling.
    let view_scroller = gtk::ScrolledWindow::builder()
        .child(&view)
        .hexpand(true)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Always)
        .overlay_scrolling(false)
        .build();
    let source_scroller = gtk::ScrolledWindow::builder()
        .child(&source)
        .hexpand(true)
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Always)
        .overlay_scrolling(false)
        .build();

    let stack = gtk::Stack::new();
    stack.set_hexpand(true);
    stack.set_vexpand(true);
    stack.add_named(&view_scroller, Some("view"));
    stack.add_named(&source_scroller, Some("edit"));
    let pill = gtk::Label::builder()
        .label("Viewing · Ctrl+E to edit")
        .css_classes(["al-view-mode-pill"])
        .halign(gtk::Align::End)
        .valign(gtk::Align::Start)
        .margin_top(10)
        .margin_end(18)
        .build();

    // Find/replace bar, overlaid at the top of the document so the rest
    // of the window stays exactly as plain as before whenever it's closed.
    let find_bar = FindBar::new();
    find_bar.widget().set_halign(gtk::Align::Fill);
    find_bar.widget().set_valign(gtk::Align::Start);
    find_bar.set_target(
        &source_buffer,
        &source,
        &source_match_tag,
        &source_active_tag,
        true,
    );

    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&stack));
    overlay.add_overlay(&pill);
    overlay.add_overlay(find_bar.widget());
    // The rendered view fills in progressively; recompute find results once
    // the last block is in (they only see rendered text).
    {
        let find_bar = find_bar.clone();
        preview.connect_render_complete(move || find_bar.refresh_if_open());
    }
    window.set_child(Some(&overlay));

    let dirty = Rc::new(Cell::new(false));
    {
        let dirty = dirty.clone();
        source_buffer.connect_changed(move |_| dirty.set(true));
    }
    let body = {
        let b = source_buffer.clone();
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
        let (stack, pill, preview, save, body, find_bar) = (
            stack.clone(),
            pill.clone(),
            preview.clone(),
            save.clone(),
            body.clone(),
            find_bar.clone(),
        );
        let (preview_view, preview_match_tag, preview_active_tag) = (
            view.clone(),
            preview_match_tag.clone(),
            preview_active_tag.clone(),
        );
        let (source_view, source_buffer, source_match_tag, source_active_tag) = (
            source.clone(),
            source_buffer.clone(),
            source_match_tag.clone(),
            source_active_tag.clone(),
        );
        Rc::new(move |edit: bool| {
            if edit {
                stack.set_visible_child_name("edit");
                pill.set_label("Editing · Ctrl+S save · Esc to view");
                find_bar.set_target(
                    &source_buffer,
                    &source_view,
                    &source_match_tag,
                    &source_active_tag,
                    true,
                );
            } else {
                save();
                preview.render(&body());
                stack.set_visible_child_name("view");
                pill.set_label("Viewing · Ctrl+E to edit");
                // `render` replaces the preview buffer's contents but
                // keeps the same `TextBuffer`/tag-table identity, so the
                // match/active tags created above are still valid here.
                find_bar.set_target(
                    preview.buffer(),
                    &preview_view,
                    &preview_match_tag,
                    &preview_active_tag,
                    false,
                );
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
        let (window, stack, set_edit, save, cfg, find_bar, view_scroller) = (
            window.clone(),
            stack.clone(),
            set_edit.clone(),
            save.clone(),
            cfg.clone(),
            find_bar.clone(),
            view_scroller.clone(),
        );
        let has_app_zoom = app.lookup_action("zoom-in").is_some();
        keys.connect_key_pressed(move |_, key, _, mods| {
            use gdk::Key;
            let editing = stack.visible_child_name().as_deref() == Some("edit");
            let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
            match key {
                Key::e | Key::E if ctrl => set_edit(!editing),
                Key::s | Key::S if ctrl => save(),
                Key::f | Key::F if ctrl => find_bar.open(false),
                Key::h | Key::H if ctrl => find_bar.open(true),
                Key::F11 => window.set_fullscreened(!window.is_fullscreen()),
                Key::Escape if find_bar.is_open() => find_bar.close(),
                Key::Escape if editing => set_edit(false),
                Key::Escape if window.is_fullscreen() => window.set_fullscreened(false),
                // Home/End jump to the top/bottom of the document while
                // reading. While editing, or while the find bar has
                // focus, leave them alone (line-start/line-end in the
                // source view, cursor movement in the find/replace
                // fields).
                Key::Home if !editing && !find_bar.is_open() => jump_to_edge(&view_scroller, false),
                Key::End if !editing && !find_bar.is_open() => jump_to_edge(&view_scroller, true),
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
