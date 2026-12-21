//! The custom titlebar: app icon + name + version badge on the left, a row
//! of icon buttons and the accent "+ New Note" button in the middle/right,
//! and (since we draw our own CSD rather than using the system titlebar
//! fully) minimize/maximize/close controls on the far right, matching the
//! reference screenshot's Windows-style window controls.
//!
//! Built as a `gtk::HeaderBar`-free plain `gtk::Box` set via
//! `ApplicationWindow::set_titlebar`, rather than using `gtk::HeaderBar`
//! itself: `HeaderBar` bakes in GNOME HIG conventions (centered title,
//! specific control placement/ordering) that actively fight the exact
//! left-aligned, custom-control-row layout the reference screenshot wants.
//! A plain `Box` gives full control at the cost of not getting
//! `HeaderBar`'s automatic window-dragging behaviour "for free" — that's
//! compensated for explicitly below.

use crate::widgets::{version_badge, IconButton};
use aletheia_icons::IconName;
use gtk::prelude::*;
use gtk::{Box as GtkBox, Orientation, Picture};

pub struct Titlebar {
    pub widget: GtkBox,
    pub new_note_button: gtk::Button,
    /// Folder icon: show/hide the notebook sidebar (Ctrl+1).
    pub toggle_sidebar_button: IconButton,
    /// Document icon: show/hide the notes list (Ctrl+2).
    pub toggle_notelist_button: IconButton,
    /// Magnifier: searches all notes (Ctrl+Shift+F).
    pub search_button: IconButton,
    /// Eye: flips between reading and editing the open note (Ctrl+E).
    pub mode_button: IconButton,
    /// Toggles fullscreen (F11).
    pub fullscreen_button: IconButton,
}

impl Titlebar {
    pub fn new(app_name: &str, version_label: &str) -> Self {
        let widget = GtkBox::new(Orientation::Horizontal, 8);
        widget.add_css_class("al-titlebar");

        // Dragging the titlebar should move the window, same as a native
        // HeaderBar — `gtk::WindowHandle` is the documented way to get
        // that behaviour on an arbitrary widget.
        let handle = gtk::WindowHandle::new();
        handle.set_hexpand(true);
        let handle_inner = GtkBox::new(Orientation::Horizontal, 8);
        handle.set_child(Some(&handle_inner));

        let logo = gtk::Image::from_resource(
            &IconName::AppLogo.resource_path(aletheia_icons::IconVariant::Default),
        );
        logo.set_pixel_size(20);
        // Discreet entry to the encrypted vault: click the app icon. (Claiming
        // the press keeps the click from starting a window drag.)
        {
            let click = gtk::GestureClick::new();
            click.set_button(1);
            click.connect_pressed(|g, _, _, _| {
                g.set_state(gtk::EventSequenceState::Claimed);
            });
            let logo2 = logo.clone();
            click.connect_released(move |_, _, _, _| {
                if let Some(win) = logo2.root().and_downcast::<gtk::Window>() {
                    crate::vault::open(&win);
                }
            });
            logo.add_controller(click);
        }
        handle_inner.append(&logo);

        // The "ALETHEIA" wordmark graphic in place of a plain text label.
        // The source asset is capped at 256px wide (plenty crisp on a 4K
        // display; the titlebar itself is far smaller), so it's just
        // scaled down here to the titlebar's actual height.
        let title = Picture::for_resource(aletheia_icons::WORDMARK_RESOURCE);
        title.set_content_fit(gtk::ContentFit::Contain);
        title.set_can_shrink(true);
        title.set_valign(gtk::Align::Center);
        title.set_height_request(20);
        title.set_css_classes(&["al-titlebar-title"]);
        title.set_alternative_text(Some(app_name));
        title.set_tooltip_text(Some(app_name));
        handle_inner.append(&title);
        handle_inner.append(&version_badge(version_label));

        widget.append(&handle);

        // Center/right icon row (search-adjacent icons seen in the
        // reference screenshot's titlebar: folder/workspace, fullscreen,
        // preview-eye, calendar, sync).
        let icon_row = GtkBox::new(Orientation::Horizontal, 2);
        let toggle_sidebar_button = IconButton::with_size(IconName::Folder, 15);
        toggle_sidebar_button.set_css_classes(&["al-titlebar-icon-button"]);
        toggle_sidebar_button.set_tooltip("Show/hide notebooks (Ctrl+1)");
        icon_row.append(&toggle_sidebar_button.widget);
        let toggle_notelist_button = IconButton::with_size(IconName::AllNotes, 15);
        toggle_notelist_button.set_css_classes(&["al-titlebar-icon-button"]);
        toggle_notelist_button.set_tooltip("Show/hide notes list (Ctrl+2)");
        icon_row.append(&toggle_notelist_button.widget);

        let search_button = IconButton::with_size(IconName::Search, 15);
        search_button.set_css_classes(&["al-titlebar-icon-button"]);
        search_button.set_tooltip("Search all notes (Ctrl+Shift+F)");
        icon_row.append(&search_button.widget);
        let mode_button = IconButton::with_size(IconName::Eye, 15);
        mode_button.set_css_classes(&["al-titlebar-icon-button"]);
        mode_button.set_tooltip("Read / edit (Ctrl+E)");
        icon_row.append(&mode_button.widget);
        let fullscreen_button = IconButton::with_size(IconName::Fullscreen, 15);
        fullscreen_button.set_css_classes(&["al-titlebar-icon-button"]);
        fullscreen_button.set_tooltip("Fullscreen (F11)");
        icon_row.append(&fullscreen_button.widget);
        icon_row.set_valign(gtk::Align::Center);
        icon_row.set_margin_end(6);
        widget.append(&icon_row);

        let new_note_button = gtk::Button::builder()
            .label("+ New Note")
            .tooltip_text("New note (Ctrl+N)")
            .css_classes(["al-new-note-button"])
            .build();
        new_note_button.set_valign(gtk::Align::Center);
        new_note_button.set_margin_start(2);
        new_note_button.set_margin_end(10);
        widget.append(&new_note_button);

        // Window controls (minimize/maximize/close). We draw these
        // ourselves (rather than `decoration-layout`) to exactly match the
        // reference screenshot's Windows-style right-aligned controls
        // regardless of the user's desktop environment/theme.
        let controls = GtkBox::new(Orientation::Horizontal, 0);
        let minimize = IconButton::with_size(IconName::Minimize, 12);
        minimize.set_css_classes(&["al-window-control-button"]);
        let maximize = IconButton::with_size(IconName::Maximize, 12);
        maximize.set_css_classes(&["al-window-control-button"]);
        let close = IconButton::with_size(IconName::Close, 12);
        close.set_css_classes(&["al-window-control-button", "al-close"]);
        controls.append(&minimize.widget);
        controls.append(&maximize.widget);
        controls.append(&close.widget);
        widget.append(&controls);

        let this = Self {
            widget,
            new_note_button,
            toggle_sidebar_button,
            toggle_notelist_button,
            search_button,
            mode_button,
            fullscreen_button,
        };
        this.wire_window_controls(&minimize, &maximize, &close);
        this
    }

    fn wire_window_controls(
        &self,
        minimize: &IconButton,
        maximize: &IconButton,
        close: &IconButton,
    ) {
        let widget = self.widget.clone();
        minimize.connect_clicked(move |_| {
            if let Some(window) = widget.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
                window.minimize();
            }
        });
        let widget = self.widget.clone();
        maximize.connect_clicked(move |_| {
            if let Some(window) = widget.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
                if window.is_maximized() {
                    window.unmaximize();
                } else {
                    window.maximize();
                }
            }
        });
        let widget = self.widget.clone();
        close.connect_clicked(move |_| {
            if let Some(window) = widget.root().and_then(|r| r.downcast::<gtk::Window>().ok()) {
                window.close();
            }
        });
    }
}

/// A thin, invisible strip overlaid on the very top of the window content
/// (i.e. just under the top bar). Dragging it up/down resizes the top bar;
/// the new height is applied live and saved to `ui.conf` on release.
///
/// The pointer position is tracked in *window* coordinates: the strip itself
/// moves while the bar grows, which would make plain drag offsets drift.
pub fn height_grip(state: &crate::state::SharedState) -> gtk::Widget {
    use crate::config::{MAX_TOPBAR_HEIGHT, MIN_TOPBAR_HEIGHT};
    let grip = GtkBox::new(Orientation::Horizontal, 0);
    grip.add_css_class("al-titlebar-grip");
    grip.set_size_request(-1, 7);
    grip.set_valign(gtk::Align::Start);
    grip.set_halign(gtk::Align::Fill);
    grip.set_cursor_from_name(Some("ns-resize"));
    grip.set_tooltip_text(Some("Drag to resize the top bar"));

    let window_y = |g: &GtkBox| -> f64 {
        g.root()
            .and_then(|r| {
                g.compute_point(
                    r.upcast_ref::<gtk::Widget>(),
                    &gtk::graphene::Point::new(0.0, 0.0),
                )
            })
            .map(|p| p.y() as f64)
            .unwrap_or(0.0)
    };
    let start: std::rc::Rc<std::cell::Cell<(f64, i32)>> = Default::default();
    let drag = gtk::GestureDrag::new();
    drag.set_button(1);
    {
        let (start, state, grip) = (start.clone(), state.clone(), grip.clone());
        drag.connect_drag_begin(move |_, _, y| {
            start.set((window_y(&grip) + y, state.ui.borrow().topbar_height));
        });
    }
    {
        let (start, state, grip) = (start.clone(), state.clone(), grip.clone());
        drag.connect_drag_update(move |g, _, dy| {
            let (abs_start, h0) = start.get();
            let (_, sy) = g.start_point().unwrap_or((0.0, 0.0));
            let now = window_y(&grip) + sy + dy;
            let h = (h0 as f64 + (now - abs_start)).round() as i32;
            let h = h.clamp(MIN_TOPBAR_HEIGHT, MAX_TOPBAR_HEIGHT);
            let mut ui = state.ui.borrow_mut();
            if ui.topbar_height != h {
                ui.topbar_height = h;
                crate::style::apply_theme(&ui);
            }
        });
    }
    {
        let state = state.clone();
        drag.connect_drag_end(move |_, _, _| state.ui.borrow().save());
    }
    grip.add_controller(drag);
    grip.upcast()
}
