//! The small pill next to the app name in the titlebar (`v1.3.9 available`
//! in the reference screenshot — i.e. it doubles as an update
//! notification, not just a static version label).

use gtk::prelude::*;

/// `label` is the full text to show (e.g. `"v0.1.0"` normally, or
/// `"v1.3.9 available"` when an update notification should be surfaced).
/// Update-check logic itself doesn't exist yet — this is purely the
/// presentational widget; see HANDOFF.md for wiring up a real update
/// check against a release feed.
pub fn version_badge(label: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(label)
        .css_classes(["al-version-badge"])
        .valign(gtk::Align::Center)
        .build()
}
