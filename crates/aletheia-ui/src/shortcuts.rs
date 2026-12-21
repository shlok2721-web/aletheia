//! The "Keyboard shortcuts" page of the Settings window.
//!
//! [`GROUPS`] is the single, human-readable list of every shortcut the app
//! responds to. Accelerators registered with `set_accels_for_action`
//! (`actions.rs`, `app_window.rs`) and the key handlers in `editor/mod.rs` /
//! `texteditor/mod.rs` are the real source of behaviour; when one of those changes,
//! update the matching row here so the page never lies.
//!
//! Key notation: one string per alternative combination, keys separated by
//! spaces (so the `+` key itself can be written `Ctrl +`).

use gtk::prelude::*;
use std::rc::Rc;

pub struct Shortcut {
    pub action: &'static str,
    /// Alternative combinations, e.g. `&["Ctrl +", "Ctrl ="]`.
    pub keys: &'static [&'static str],
}

pub struct Group {
    pub title: &'static str,
    pub items: &'static [Shortcut],
}

const fn s(action: &'static str, keys: &'static [&'static str]) -> Shortcut {
    Shortcut { action, keys }
}

pub const GROUPS: &[Group] = &[
    Group {
        title: "General",
        items: &[
            s("New note", &["Ctrl N"]),
            s("Find in current note", &["Ctrl F"]),
            s("Find and replace in current note", &["Ctrl H"]),
            s("Search all notes", &["Ctrl Shift F"]),
            s("Switch between Read and Edit", &["Ctrl E"]),
            s("Toggle folders panel", &["Ctrl 1"]),
            s("Toggle notes panel", &["Ctrl 2"]),
            s("Toggle fullscreen", &["F11"]),
            s("Open settings", &["Ctrl ,"]),
            s("Show keyboard shortcuts", &["Ctrl /", "Ctrl ?"]),
            s("Quit", &["Ctrl Q"]),
        ],
    },
    Group {
        title: "View",
        items: &[
            s("Larger text", &["Ctrl +", "Ctrl ="]),
            s("Smaller text", &["Ctrl -"]),
            s("Reset text size", &["Ctrl 0"]),
        ],
    },
    Group {
        title: "Text formatting (edit mode)",
        items: &[
            s("Bold", &["Ctrl B"]),
            s("Italic", &["Ctrl I"]),
            s("Underline", &["Ctrl U"]),
            s("Strikethrough", &["Ctrl Shift X"]),
            s("Highlight", &["Ctrl Shift M"]),
            s("Inline code", &["Ctrl `"]),
            s("Superscript", &["Ctrl Alt S"]),
            s("Subscript", &["Ctrl Alt L"]),
            s("Insert link", &["Ctrl K"]),
        ],
    },
    Group {
        title: "Blocks (edit mode)",
        items: &[
            s("Cycle heading level", &["Ctrl Shift H"]),
            s("Bulleted list", &["Ctrl Shift L"]),
            s("Numbered list", &["Ctrl Shift O"]),
            s("Task list", &["Ctrl Shift T"]),
            s("Quote", &["Ctrl Shift Q"]),
            s("Code block", &["Ctrl Alt C"]),
            s("Insert table", &["Ctrl Alt T"]),
            s("Insert horizontal rule", &["Ctrl Shift D"]),
            s("Insert image", &["Ctrl Shift I"]),
            s("Indent", &["Ctrl ]"]),
            s("Outdent", &["Ctrl ["]),
            s("Continue list on new line", &["Enter"]),
        ],
    },
    Group {
        title: "Editing",
        items: &[
            s("Undo", &["Ctrl Z"]),
            s("Redo", &["Ctrl Y", "Ctrl Shift Z"]),
        ],
    },
    Group {
        title: "Find bar",
        items: &[
            s("Next match", &["Enter"]),
            s("Previous match", &["Shift Enter"]),
            s("Close find bar", &["Esc"]),
        ],
    },
    Group {
        title: "Opened files (text editor window)",
        items: &[
            s("Open file", &["Ctrl O"]),
            s("Save file / save all", &["Ctrl S", "Ctrl Shift S"]),
            s("Close tab", &["Ctrl W"]),
            s("Next / previous tab", &["Ctrl Tab", "Ctrl Shift Tab"]),
            s("Markdown: rendered view / source editor", &["Ctrl E"]),
            s("Markdown: back to rendered view", &["Esc"]),
            s("Markdown source: bold", &["Ctrl B"]),
            s("Markdown source: italic", &["Ctrl I"]),
            s("Markdown source: underline", &["Ctrl U"]),
            s("Markdown source: insert link", &["Ctrl K"]),
            s("Markdown source: inline code", &["Ctrl `"]),
            s("Markdown source: strikethrough", &["Ctrl Shift X"]),
            s("Markdown source: highlight", &["Ctrl Shift M"]),
            s("Markdown source: cycle heading level", &["Ctrl Shift H"]),
            s("Markdown source: bulleted list", &["Ctrl Shift L"]),
            s("Markdown source: numbered list", &["Ctrl Shift O"]),
            s("Markdown source: task list", &["Ctrl Shift T"]),
            s("Markdown source: quote", &["Ctrl Shift Q"]),
            s("Markdown source: indent line", &["Ctrl ]"]),
            s("Markdown source: outdent line", &["Ctrl ["]),
            s("Markdown rendered view: align left", &["Ctrl Alt L"]),
            s("Markdown rendered view: align centre", &["Ctrl Alt E"]),
            s("Markdown rendered view: align right", &["Ctrl Alt R"]),
            s("Markdown rendered view: justify", &["Ctrl Alt J"]),
            s(
                "Markdown source: space-aligned text → table (selection or block at caret)",
                &["Ctrl Alt G"],
            ),
            s("Go to line or percentage", &["Ctrl G"]),
            s("Find / find and replace", &["Ctrl F", "Ctrl H"]),
            s(
                "Replace current / replace all (in the replace field)",
                &["Enter", "Ctrl Enter"],
            ),
            s(
                "Jump to start / end of document (rendered view)",
                &["Home", "End"],
            ),
            s("Show keyboard shortcuts", &["Ctrl /", "Ctrl ?"]),
            s("Toggle fullscreen", &["F11"]),
        ],
    },
    Group {
        title: "Tables (read mode, mouse)",
        items: &[
            s("Resize a column", &["Drag a column border"]),
            s(
                "Reset columns to fit the window",
                &["Double-click a border"],
            ),
        ],
    },
];

/// Words that identify a shortcut for the filter box (lower-case).
fn haystack(group: &Group, item: &Shortcut) -> String {
    format!("{} {} {}", group.title, item.action, item.keys.join(" ")).to_lowercase()
}

fn keycap_row(combo: &str) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    // Mouse gestures are plain text, not key caps.
    let tokens: Vec<&str> = if combo.contains("border") {
        vec![combo]
    } else {
        combo.split(' ').collect()
    };
    for (i, key) in tokens.iter().enumerate() {
        if i > 0 && !combo.contains("border") {
            row.append(
                &gtk::Label::builder()
                    .label("+")
                    .css_classes(["al-keycap-plus"])
                    .build(),
            );
        }
        row.append(
            &gtk::Label::builder()
                .label(*key)
                .css_classes(["al-keycap"])
                .build(),
        );
    }
    row
}

/// Builds the whole page: a filter box above a scrolling, grouped list.
pub fn build_page() -> gtk::Widget {
    let page = gtk::Box::new(gtk::Orientation::Vertical, 8);
    page.set_margin_top(14);
    page.set_margin_bottom(14);
    page.set_margin_start(18);
    page.set_margin_end(18);

    let search = gtk::SearchEntry::builder()
        .placeholder_text("Filter shortcuts…")
        .hexpand(true)
        .css_classes(["al-search-entry"])
        .build();
    page.append(&search);

    let list = gtk::Box::new(gtk::Orientation::Vertical, 2);
    let mut sections: Vec<(gtk::Box, Vec<(gtk::Box, String)>)> = Vec::new();

    for group in GROUPS {
        let section = gtk::Box::new(gtk::Orientation::Vertical, 2);
        section.append(
            &gtk::Label::builder()
                .label(group.title.to_uppercase())
                .halign(gtk::Align::Start)
                .css_classes(["al-shortcut-group"])
                .build(),
        );
        let mut rows = Vec::new();
        for item in group.items {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.add_css_class("al-shortcut-row");
            row.append(
                &gtk::Label::builder()
                    .label(item.action)
                    .halign(gtk::Align::Start)
                    .hexpand(true)
                    .xalign(0.0)
                    .wrap(true)
                    .build(),
            );
            // Up to two alternatives read fine side by side ("Ctrl Z  or  Ctrl Shift Z").
            // More than that starts to overflow and run together, so stack
            // each combo on its own line instead, with a faint divider
            // between them for clear separation.
            let keys: gtk::Widget = if item.keys.len() > 2 {
                let stack = gtk::Box::new(gtk::Orientation::Vertical, 4);
                stack.set_halign(gtk::Align::End);
                stack.add_css_class("al-shortcut-keys-stack");
                for (i, combo) in item.keys.iter().enumerate() {
                    if i > 0 {
                        stack.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
                    }
                    let line = keycap_row(combo);
                    line.set_halign(gtk::Align::End);
                    stack.append(&line);
                }
                stack.upcast()
            } else {
                let keys = gtk::Box::new(gtk::Orientation::Horizontal, 8);
                keys.set_halign(gtk::Align::End);
                for (i, combo) in item.keys.iter().enumerate() {
                    if i > 0 {
                        keys.append(
                            &gtk::Label::builder()
                                .label("or")
                                .css_classes(["dim-label"])
                                .build(),
                        );
                    }
                    keys.append(&keycap_row(combo));
                }
                keys.upcast()
            };
            row.append(&keys);
            section.append(&row);
            rows.push((row, haystack(group, item)));
        }
        list.append(&section);
        sections.push((section, rows));
    }

    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&list)
        .build();
    page.append(&scroller);

    let empty = gtk::Label::builder()
        .label("No shortcut matches your filter.")
        .css_classes(["dim-label"])
        .visible(false)
        .margin_top(24)
        .build();
    page.append(&empty);

    let sections = Rc::new(sections);
    {
        let (sections, empty, scroller) = (sections.clone(), empty.clone(), scroller.clone());
        search.connect_search_changed(move |entry| {
            let query = entry.text().to_lowercase();
            let terms: Vec<&str> = query.split_whitespace().collect();
            let mut any = false;
            for (section, rows) in sections.iter() {
                let mut section_any = false;
                for (row, hay) in rows {
                    let show = terms.iter().all(|t| hay.contains(t));
                    row.set_visible(show);
                    section_any |= show;
                }
                section.set_visible(section_any);
                any |= section_any;
            }
            empty.set_visible(!any);
            scroller.set_visible(any);
        });
    }

    page.upcast()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shortcut_has_keys() {
        for g in GROUPS {
            assert!(!g.items.is_empty(), "{}", g.title);
            for it in g.items {
                assert!(!it.action.is_empty());
                assert!(!it.keys.is_empty(), "{}", it.action);
            }
        }
    }
}
