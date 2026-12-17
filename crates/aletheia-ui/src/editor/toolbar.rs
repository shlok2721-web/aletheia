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
    InsertElement,
    Heading,
    Bold,
    Italic,
    Underline,
    Strikethrough,
    Highlight,
    TextColor,
    Link,
    ListBullet,
    ListOrdered,
    ListTask,
    Undo,
    Redo,
    Code,
    CodeBlock,
    Table,
    OutlineList,
    Divider,
    AlignLeft,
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

        add(Action::InsertElement, IconName::Plus, "Insert");
        add(Action::Heading, IconName::Heading, "Heading");
        separator(&widget);
        add(Action::Bold, IconName::Bold, "Bold (Ctrl+B)");
        add(Action::Italic, IconName::Italic, "Italic (Ctrl+I)");
        add(Action::Underline, IconName::Underline, "Underline (Ctrl+U)");
        add(
            Action::Strikethrough,
            IconName::Strikethrough,
            "Strikethrough",
        );
        add(Action::Highlight, IconName::Highlighter, "Highlight");
        add(Action::TextColor, IconName::TextColor, "Text color");
        separator(&widget);
        add(Action::Link, IconName::Link, "Insert link");
        add(Action::ListBullet, IconName::ListBullet, "Bulleted list");
        add(Action::ListOrdered, IconName::ListOrdered, "Numbered list");
        add(Action::ListTask, IconName::ListTask, "Task list");
        separator(&widget);
        add(Action::Code, IconName::Code, "Inline code");
        add(Action::CodeBlock, IconName::CodeBlock, "Code block");
        add(Action::Table, IconName::Table, "Insert table");
        add(Action::OutlineList, IconName::OutlineList, "Outline");
        add(Action::Divider, IconName::Divider, "Divider");
        separator(&widget);
        add(Action::AlignLeft, IconName::AlignLeft, "Align left");
        add(Action::Outdent, IconName::Outdent, "Outdent");
        add(Action::Indent, IconName::Indent, "Indent");
        separator(&widget);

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
