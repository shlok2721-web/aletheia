//! Loads `resources/style.css` (see that file for the actual theme) onto
//! the default `gdk::Display`.
//!
//! This is embedded via `include_str!` rather than a compiled GResource
//! bundle (contrast with `aletheia-icons`, which *does* use a GResource):
//! CSS text has no binary assets to bundle alongside it and `gtk::CssProvider::load_from_string`
//! is just as fast, so adding a second `build.rs` + `glib-compile-resources`
//! step to this crate for one text file isn't worth the extra moving part.
//! If this crate grows actual binary assets (custom cursors, background
//! images) later, revisit and fold CSS into the same GResource bundle at
//! that point.

const STYLE_CSS: &str = include_str!("../resources/style.css");

/// Call once at startup, after `gtk::init()` and after the default display
/// is available (i.e. from `Application::connect_startup`, not before).
pub fn load() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(STYLE_CSS);
    let display =
        gdk::Display::default().expect("no default GdkDisplay — is a display server running?");
    gtk::style_context_add_provider_for_display(
        &display,
        &provider,
        gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
    );
}
