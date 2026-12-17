//! Styling: the built-in theme, text zoom, and the optional user stylesheet.
//!
//! Three layers, lowest to highest priority:
//! 1. `resources/style.css` — the built-in theme (embedded with
//!    `include_str!`; no GResource step needed for one text file).
//! 2. Text zoom — implemented by scaling GTK's `gtk-xft-dpi` setting rather
//!    than rewriting every font size in the CSS. All of the theme's sizes
//!    are in `pt`, and the rendered-Markdown text tags are sized by Pango,
//!    so a DPI change scales *all* text consistently (titles, breadcrumbs,
//!    note list, editor, preview) with one setter.
//! 3. `~/.config/aletheia/user.css` — optional, hand-edited overrides that
//!    persist across launches (see [`crate::config::user_css_path`]).
//!    `aletheia --editUI` creates a commented template, opens it in your
//!    editor and live-reloads it on every save ([`enter_edit_ui_mode`]).

use crate::config;
use gtk::prelude::*;
use std::cell::{Cell, RefCell};

const STYLE_CSS: &str = include_str!("../resources/style.css");

/// Written to `user.css` the first time `--editUI` runs.
const USER_CSS_TEMPLATE: &str = r#"/*
 * Aletheia user stylesheet.
 *
 * Anything here is loaded on top of the built-in theme every time the app
 * starts, so these tweaks are permanent. Start the app with `--editUI` to
 * have it re-apply this file live whenever you save it.
 *
 * Uncomment and change what you like. Colors (defaults shown):
 */

/* @define-color al_accent       #e8744a; */
/* @define-color al_bg           #0b0b0a; */
/* @define-color al_bg_panel     #121210; */
/* @define-color al_text         #e9e9e7; */

/* Denser / airier note list rows: */
/* .al-note-row { padding: 6px 14px; } */

/* Sidebar rows: */
/* .al-notebook-row { padding: 3px 10px; } */

/* Make the pane drag-handles wider or more visible: */
/* paned > separator { min-width: 7px; } */
"#;

thread_local! {
    static FONT_BASE_DPI: Cell<i32> = const { Cell::new(0) };
    static USER_PROVIDER: gtk::CssProvider = gtk::CssProvider::new();
    static MONITORS: RefCell<Vec<gio::FileMonitor>> = const { RefCell::new(Vec::new()) };
}

/// Call once at startup, after `gtk::init()` and after the default display
/// is available (i.e. from `Application::connect_startup`, not before).
pub fn load() {
    let display =
        gdk::Display::default().expect("no default GdkDisplay — is a display server running?");

    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLE_CSS);
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );

    // The user stylesheet sits above the built-in theme.
    USER_PROVIDER.with(|p| {
        gtk::style_context_add_provider_for_display(
            &display,
            p,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 10,
        );
    });
    reload_user_css();
}

/// (Re)read `user.css` into its provider. Missing file => no overrides.
/// A syntax error in the file is reported by GTK as a warning and the
/// rest of the file still applies; it can never crash the app.
pub fn reload_user_css() {
    let text = std::fs::read_to_string(config::user_css_path()).unwrap_or_default();
    USER_PROVIDER.with(|p| p.load_from_string(&text));
}

/// Scale all text in the app. `scale` is a multiplier (1.0 = normal).
pub fn apply_font_scale(scale: f64) {
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    let base = FONT_BASE_DPI.with(|b| {
        if b.get() <= 0 {
            // Capture the system's DPI before the first change we make.
            let current = settings.gtk_xft_dpi();
            b.set(if current > 0 { current } else { 96 * 1024 });
        }
        b.get()
    });
    settings.set_gtk_xft_dpi(((f64::from(base)) * scale).round() as i32);
}

/// `--editUI`: make manual UI customisation convenient.
///
/// * creates `user.css` (with a commented template) and `ui.conf` if they
///   don't exist yet,
/// * opens `user.css` in the default text editor,
/// * live-reloads `user.css` whenever it is saved,
/// * outlines the pane drag-handles on `window` (CSS class `al-edit-ui`)
///   as a reminder that dragging them is saved automatically.
pub fn enter_edit_ui_mode(window: &gtk::ApplicationWindow, cfg: &config::UiConfig) {
    let dir = config::config_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("--editUI: cannot create {}: {e}", dir.display());
        return;
    }
    let css_path = config::user_css_path();
    if !css_path.exists() {
        if let Err(e) = std::fs::write(&css_path, USER_CSS_TEMPLATE) {
            log::warn!("--editUI: cannot create {}: {e}", css_path.display());
        }
    }
    if !config::config_path().exists() {
        cfg.save();
    }

    eprintln!("aletheia --editUI");
    eprintln!(
        "  styles : {}   (live-reloaded on save)",
        css_path.display()
    );
    eprintln!(
        "  layout : {}   (pane widths/zoom; written by the app)",
        config::config_path().display()
    );

    window.add_css_class("al-edit-ui");

    let file = gio::File::for_path(&css_path);
    match file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
        Ok(monitor) => {
            monitor.connect_changed(|_, _, _, _| reload_user_css());
            MONITORS.with(|m| m.borrow_mut().push(monitor));
        }
        Err(e) => log::warn!("--editUI: cannot watch {}: {e}", css_path.display()),
    }

    if let Err(e) = gio::AppInfo::launch_default_for_uri(&file.uri(), gio::AppLaunchContext::NONE) {
        log::warn!(
            "--editUI: could not open an editor for {}: {e}",
            css_path.display()
        );
    }
}
