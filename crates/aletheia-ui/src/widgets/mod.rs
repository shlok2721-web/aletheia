//! Small reusable widget constructors shared across the sidebar, note
//! list, titlebar and editor toolbar. These are plain functions returning
//! a built `gtk::Widget` (or a specific subtype), not custom `glib::Object`
//! subclasses — Aletheia doesn't currently need any widget with its own
//! GObject identity (signals, properties discoverable from CSS/Builder
//! files, etc.), so composition-over-subclassing keeps the code simpler.
//! If a widget here grows enough internal state/behaviour that it starts
//! wanting its own signals, that's the signal (no pun intended) to
//! convert it to a proper `gtk::glib::subclass` widget — see `icon_button.rs`
//! for the most likely first candidate, and HANDOFF.md.

mod find_bar;
mod icon_button;
mod menu;
mod prompt;
mod version_badge;

pub use find_bar::{add_search_tags, FindBar};
pub use icon_button::IconButton;
pub use menu::{danger_menu_item, menu_heading, menu_item, menu_separator};
pub use prompt::{confirm, prompt_text};
pub use version_badge::version_badge;
