//! Compiles `assets/aletheia-icons.gresource.xml` (plus everything it
//! references under `assets/icons/`) into a single `.gresource` binary
//! blob in `OUT_DIR`, which `src/lib.rs` embeds via
//! `gio::resources_register_include!`. This is the standard gtk4-rs
//! pattern (see the gtk4-rs book's "Resources" chapter) — nothing
//! Aletheia-specific here, just wiring.
//!
//! Requires `glib-compile-resources` to be on `PATH` at build time (it
//! ships with GLib's dev tools package — on Debian/Ubuntu that's
//! `libglib2.0-dev-bin`, on Fedora `glib2-devel`). This is a build-time
//! only requirement; the resulting binary has no runtime dependency on the
//! tool.

fn main() {
    glib_build_tools::compile_resources(
        &["assets"],
        "assets/aletheia-icons.gresource.xml",
        "aletheia-icons.gresource",
    );
}
