//! Builds the [`gtk::TextTagTable`] shared by every rendered note buffer.
//!
//! **Why one shared tag table definition but a *new* `TextBuffer` (and
//! hence conceptually a fresh tag table) per note?** GTK's `TextTag`
//! objects aren't `Clone`/shareable across buffers in a meaningful way for
//! our purposes here (a `TextTagTable` is tied to the buffer(s) it's
//! attached to), so [`build_tag_table`] is a *constructor* called once per
//! `MarkdownBuffer` (see `buffer.rs`), not a singleton. It's cheap (a few
//! dozen small GObjects) and keeping it per-buffer means per-note state
//! (not currently needed, but e.g. a future "this note's accent color
//! override") has somewhere to live without cross-note interference.
//!
//! Tag names are plain `&'static str` constants in [`names`] rather than an
//! enum, because `gtk::TextTagTable::lookup` takes a `&str` — an enum
//! would just add a conversion step with no extra type safety (a typo in a
//! `names::` constant usage is still a compile error, since it's a path,
//! not a string literal, at every call site that matters).

use crate::theme::Theme;
use glib::translate::IntoGlib;
use gtk::{TextTag, TextTagTable};

pub mod names {
    pub const BOLD: &str = "al-bold";
    pub const ITALIC: &str = "al-italic";
    pub const UNDERLINE: &str = "al-underline";
    pub const STRIKETHROUGH: &str = "al-strikethrough";
    pub const HIGHLIGHT: &str = "al-highlight";
    pub const SUPERSCRIPT: &str = "al-superscript";
    pub const SUBSCRIPT: &str = "al-subscript";
    pub const CODE: &str = "al-code";
    pub const CODE_BLOCK: &str = "al-code-block";
    pub const LINK: &str = "al-link";
    pub const BLOCKQUOTE: &str = "al-blockquote";
    pub const MUTED: &str = "al-muted";
    pub const LIST_MARKER: &str = "al-list-marker";
    pub const TABLE_HEADER: &str = "al-table-header";

    pub fn heading(level: u8) -> String {
        format!("al-heading-{level}")
    }
}

pub fn build_tag_table(theme: &Theme) -> TextTagTable {
    let table = TextTagTable::new();
    let add = |tag: TextTag| {
        table.add(&tag);
    };

    for level in 1..=6u8 {
        add(
            TextTag::builder()
                .name(&names::heading(level))
                .weight(pango::Weight::Bold.into_glib())
                .scale(Theme::heading_scale(level))
                .pixels_above_lines(if level <= 2 { 14 } else { 8 })
                .pixels_below_lines(6)
                .foreground(theme.text_primary)
                .build(),
        );
    }

    add(TextTag::builder()
        .name(names::BOLD)
        .weight(pango::Weight::Bold.into_glib())
        .build());

    add(TextTag::builder()
        .name(names::ITALIC)
        .style(pango::Style::Italic)
        .build());

    add(TextTag::builder()
        .name(names::UNDERLINE)
        .underline(pango::Underline::Single)
        .build());

    add(TextTag::builder()
        .name(names::STRIKETHROUGH)
        .strikethrough(true)
        .build());

    add(TextTag::builder()
        .name(names::HIGHLIGHT)
        .background(theme.highlight_bg)
        .foreground(theme.highlight_fg)
        .build());

    add(TextTag::builder()
        .name(names::SUPERSCRIPT)
        .rise(6000) // Pango units; positive = raised
        .scale(0.75)
        .build());

    add(TextTag::builder()
        .name(names::SUBSCRIPT)
        .rise(-4000)
        .scale(0.75)
        .build());

    add(TextTag::builder()
        .name(names::CODE)
        .family(theme.monospace_family)
        .background(theme.code_bg)
        .foreground(theme.code_fg)
        .build());

    add(TextTag::builder()
        .name(names::CODE_BLOCK)
        .family(theme.monospace_family)
        .background(theme.code_bg)
        .foreground(theme.code_fg)
        .left_margin(12)
        .right_margin(12)
        .pixels_above_lines(8)
        .pixels_below_lines(8)
        .wrap_mode(gtk::WrapMode::None)
        .build());

    add(TextTag::builder()
        .name(names::LINK)
        .foreground(theme.link)
        .underline(pango::Underline::Single)
        .build());

    add(TextTag::builder()
        .name(names::BLOCKQUOTE)
        .left_margin(18)
        .foreground(theme.text_muted)
        .style(pango::Style::Italic)
        .build());

    add(TextTag::builder()
        .name(names::MUTED)
        .foreground(theme.text_muted)
        .build());

    add(TextTag::builder()
        .name(names::LIST_MARKER)
        .foreground(theme.accent)
        .weight(pango::Weight::Bold.into_glib())
        .build());

    add(TextTag::builder()
        .name(names::TABLE_HEADER)
        .weight(pango::Weight::Bold.into_glib())
        .foreground(theme.text_primary)
        .build());

    table
}

/// Convenience: look up a tag by one of the [`names`] constants and panic
/// with a clear message if it's missing (which would only happen if
/// `build_tag_table` and the renderer in `buffer.rs` have drifted apart —
/// a programmer error, not a runtime/user-facing condition, hence the
/// panic rather than threading an `Option` through every call site in the
/// renderer's hot loop).
pub fn get<'a>(table: &'a TextTagTable, name: &str) -> TextTag {
    table
        .lookup(name)
        .unwrap_or_else(|| panic!("tag {name:?} missing from tag table — renderer/tags.rs have drifted apart"))
}
