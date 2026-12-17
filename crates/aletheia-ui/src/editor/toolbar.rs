//! [`Toolbar`] — the row of formatting buttons docked at the bottom of the
//! editor pane in the reference screenshot (bold/italic/underline/strike,
//! lists, link, code, table, alignment/indent, undo/redo, ...).
//!
//! This module only builds the widget and exposes [`Toolbar::connect`] for
//! wiring each button's click to an [`Action`]; the *behaviour* of each
//! action (how to actually mutate the source buffer) lives in
//! `editor/mod.rs::EditorPane`, which is the thing that owns the
//! `gtk::TextBuffer` the toolbar edits. Keeping "what button did they
//! press" (here) separate from "what does that do to the buffer" (there)
//! means this module has zero GTK-text-buffer-manipulation logic to review
//! when auditing just the toolbar's layout/icons, and vice versa.

use crate::widgets::IconButton;
use aletheia_icons::IconName;
use gtk::prelude::*;
use gtk::{Box as GtkBox, Orientation, Separator};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Action {
    Heading,
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Highlight,
    Superscript,
    Subscript,
    Link,
    Image,
    ListBullet,
    ListOrdered,
    ListTask,
    Quote,
    Undo,
    Redo,
    Code,
    CodeBlock,
    Table,
    Divider,
    Indent,
    Outdent,
}

pub struct Toolbar {
    pub widget: GtkBox,
    buttons: HashMap<Action, IconButton>,
}

impl Toolbar {
    pub fn new() -> Self {
        let widget = GtkBox::new(Orientation::Horizontal, 2);
        widget.add_css_class("al-editor-toolbar");

        let mut buttons = HashMap::new();
        let mut add = |action: Action, icon: IconName, tooltip: &str| {
            let btn = IconButton::with_size(icon, 15);
            btn.set_css_classes(&["al-toolbar-button"]);
            btn.set_tooltip(tooltip);
            widget.append(&btn.widget);
            buttons.insert(action, btn);
        };

        add(
            Action::Heading,
            IconName::Heading,
            "Heading — cycle H1 / H2 / H3 / off (Ctrl+Shift+H)",
        );
        separator(&widget);
        add(Action::Bold, IconName::Bold, "Bold (Ctrl+B)");
        add(Action::Italic, IconName::Italic, "Italic (Ctrl+I)");
        add(Action::Underline, IconName::Underline, "Underline (Ctrl+U)");
        add(
            Action::Strikethrough,
            IconName::Strikethrough,
            "Strikethrough (Ctrl+Shift+X)",
        );
        add(
            Action::Highlight,
            IconName::Highlighter,
            "Highlight (Ctrl+Shift+M)",
        );
        add(
            Action::Superscript,
            IconName::Superscript,
            "Superscript (Ctrl+Alt+S)",
        );
        add(
            Action::Subscript,
            IconName::Subscript,
            "Subscript (Ctrl+Alt+L)",
        );
        separator(&widget);
        add(Action::Link, IconName::Link, "Link (Ctrl+K)");
        add(
            Action::Image,
            IconName::Frame,
            "Insert image (Ctrl+Shift+I)",
        );
        add(
            Action::ListBullet,
            IconName::ListBullet,
            "Bulleted list (Ctrl+Shift+L)",
        );
        add(
            Action::ListOrdered,
            IconName::ListOrdered,
            "Numbered list (Ctrl+Shift+O)",
        );
        add(
            Action::ListTask,
            IconName::ListTask,
            "Task list (Ctrl+Shift+T)",
        );
        add(Action::Quote, IconName::Blockquote, "Quote (Ctrl+Shift+Q)");
        separator(&widget);
        add(Action::Code, IconName::Code, "Inline code (Ctrl+backtick)");
        add(
            Action::CodeBlock,
            IconName::CodeBlock,
            "Code block (Ctrl+Alt+C)",
        );
        add(Action::Table, IconName::Table, "Insert table (Ctrl+Alt+T)");
        add(Action::Divider, IconName::Divider, "Divider (Ctrl+Shift+D)");
        separator(&widget);
        add(Action::Outdent, IconName::Outdent, "Outdent (Ctrl+[)");
        add(Action::Indent, IconName::Indent, "Indent (Ctrl+])");

        let spacer = GtkBox::new(Orientation::Horizontal, 0);
        spacer.set_hexpand(true);
        widget.append(&spacer);

        add(Action::Undo, IconName::Undo, "Undo (Ctrl+Z)");
        add(Action::Redo, IconName::Redo, "Redo (Ctrl+Shift+Z)");

        Self { widget, buttons }
    }

    pub fn connect(&self, action: Action, f: impl Fn() + 'static) {
        if let Some(btn) = self.buttons.get(&action) {
            btn.connect_clicked(move |_| f());
        } else {
            log::warn!("Toolbar::connect called for an action with no button: {action:?}");
        }
    }

    /// Reflect "is this formatting active at the cursor" (e.g. Bold
    /// lights up while the caret is inside `**...**`) by toggling the
    /// button's accent colorway. Called from `EditorPane`'s
    /// cursor-moved handler. Not yet wired up to real cursor-context
    /// detection — see HANDOFF.md; the plumbing (this method) exists so
    /// that follow-up work is "detect context, call this" rather than
    /// also needing new toolbar API.
    pub fn set_active(&self, action: Action, active: bool) {
        if let Some(btn) = self.buttons.get(&action) {
            btn.set_toggled(active);
        }
    }
}

fn separator(parent: &GtkBox) {
    let sep = Separator::new(Orientation::Vertical);
    sep.add_css_class("al-toolbar-separator");
    parent.append(&sep);
}

impl Default for Toolbar {
    fn default() -> Self {
        Self::new()
    }
}
