//! Tiny helpers for building context-menu popovers out of flat buttons.

use gtk::prelude::*;

/// One clickable row inside a context-menu popover.
pub fn menu_item(label: &str) -> gtk::Button {
    let text = gtk::Label::builder()
        .label(label)
        .halign(gtk::Align::Start)
        .build();
    gtk::Button::builder()
        .child(&text)
        .css_classes(["flat", "al-context-item"])
        .build()
}

/// Same as [`menu_item`] but drawn in the danger colour (delete actions).
pub fn danger_menu_item(label: &str) -> gtk::Button {
    let b = menu_item(label);
    b.add_css_class("danger");
    b
}

/// Small muted caption between groups of menu items.
pub fn menu_heading(label: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(label)
        .halign(gtk::Align::Start)
        .css_classes(["al-context-heading"])
        .build()
}

/// Thin horizontal rule between groups of menu items.
pub fn menu_separator() -> gtk::Separator {
    let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
    sep.add_css_class("al-context-separator");
    sep
}
