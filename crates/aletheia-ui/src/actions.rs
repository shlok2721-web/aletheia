//! Application-wide `GAction`s and their keyboard accelerators.
//!
//! App-level (work regardless of focus, registered here):
//! - `Ctrl+Q` quit
//! - `Ctrl++` / `Ctrl+=` / `Ctrl+Numpad+` — bigger text
//! - `Ctrl+-` / `Ctrl+Numpad-` — smaller text
//! - `Ctrl+0` — reset text size
//!
//! Window-level actions that need the widgets (`win.new-note`,
//! `win.toggle-sidebar`, `win.toggle-notelist`) are added by
//! [`crate::app_window::AppWindow::new`], which also binds their
//! accelerators (`Ctrl+N`, `Ctrl+1`, `Ctrl+2`).
//!
//! The zoom level is persisted in `ui.conf` (see [`crate::config`]) every
//! time it changes, so the app reopens at the size you left it.

use crate::state::SharedState;
use crate::style;
use gtk::prelude::*;
use gtk::{gio, Application};

pub fn install(app: &Application, state: &SharedState) {
    let quit = gio::SimpleAction::new("quit", None);
    {
        let app = app.clone();
        quit.connect_activate(move |_, _| app.quit());
    }
    app.add_action(&quit);
    app.set_accels_for_action("app.quit", &["<Ctrl>Q"]);

    // Restore the saved text size now that the display exists.
    style::apply_font_scale(state.ui.borrow().font_scale);

    add_zoom_action(
        app,
        state,
        "zoom-in",
        &["<Ctrl>plus", "<Ctrl>equal", "<Ctrl>KP_Add"],
        |ui| ui.zoom_by(1),
    );
    add_zoom_action(
        app,
        state,
        "zoom-out",
        &["<Ctrl>minus", "<Ctrl>KP_Subtract"],
        |ui| ui.zoom_by(-1),
    );
    add_zoom_action(
        app,
        state,
        "zoom-reset",
        &["<Ctrl>0", "<Ctrl>KP_0"],
        |ui| ui.reset_zoom(),
    );
}

fn add_zoom_action(
    app: &Application,
    state: &SharedState,
    name: &str,
    accels: &[&str],
    change: impl Fn(&mut crate::config::UiConfig) + 'static,
) {
    let action = gio::SimpleAction::new(name, None);
    {
        let state = state.clone();
        action.connect_activate(move |_, _| {
            let scale = {
                let mut ui = state.ui.borrow_mut();
                change(&mut ui);
                ui.font_scale
            };
            style::apply_font_scale(scale);
            state.save_ui_config();
        });
    }
    app.add_action(&action);
    app.set_accels_for_action(&format!("app.{name}"), accels);
}
