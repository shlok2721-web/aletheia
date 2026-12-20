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
    /// Applied to every top-level run. Created FIRST so it has the lowest
    /// priority and every other tag can override its spacing.
    pub const BODY: &str = "al-body";
    /// The tiny empty paragraph inserted between two blocks (≈ a CSS
    /// paragraph margin; much smaller than a full blank line).
    pub const GAP: &str = "al-gap";
    pub const CODE_PAD: &str = "al-code-pad";
    pub const CODE_LANG: &str = "al-code-lang";

    // --- Per-token syntax highlighting inside fenced code blocks ----------
    // (Obsidian Warm pass — see `crate::syntax`.) One tag per
    // `theme::SyntaxPalette` field; applied *on top of* `CODE_BLOCK` so
    // they only override the foreground color, keeping the block's
    // monospace family / background / margins from `CODE_BLOCK`.
    pub const SYN_COMMENT: &str = "al-syn-comment";
    pub const SYN_STRING: &str = "al-syn-string";
    pub const SYN_NUMBER: &str = "al-syn-number";
    pub const SYN_KEYWORD: &str = "al-syn-keyword";
    pub const SYN_BOOLEAN: &str = "al-syn-boolean";
    pub const SYN_CONSTANT: &str = "al-syn-constant";
    pub const SYN_DECORATOR: &str = "al-syn-decorator";
    pub const SYN_FUNCTION: &str = "al-syn-function";
    pub const SYN_BUILTIN: &str = "al-syn-builtin";

    /// Deepest list level that gets its own indent tag; deeper lists reuse it.
    pub const MAX_LIST_DEPTH: usize = 8;

    pub fn list(depth: usize) -> String {
        format!("al-list-{}", depth.min(MAX_LIST_DEPTH - 1))
    }

    pub fn heading(level: u8) -> String {
        format!("al-heading-{level}")
    }
}

pub fn build_tag_table(theme: &Theme) -> TextTagTable {
    let table = TextTagTable::new();
    let add = |tag: TextTag| {
        table.add(&tag);
    };

    // Lowest priority: generous leading between wrapped lines (the "book"
    // feel) and a little space after each paragraph. Everything below can
    // override these.
    add(TextTag::builder()
        .name(names::BODY)
        .pixels_inside_wrap(6)
        .pixels_below_lines(2)
        .justification(gtk::Justification::Left)
        .build());

    for level in 1..=6u8 {
        add(TextTag::builder()
            .name(names::heading(level))
            .weight(pango::Weight::Semibold.into_glib())
            .scale(Theme::heading_scale(level))
            .pixels_above_lines(if level <= 2 { 12 } else { 8 })
            .pixels_below_lines(if level <= 2 { 4 } else { 2 })
            .pixels_inside_wrap(2)
            // One color per level (Obsidian Warm pass): `heading_colors` is
            // indexed 0 = H1 .. 5 = H6, so `level - 1`.
            .foreground(theme.heading_colors[(level - 1) as usize])
            .justification(gtk::Justification::Left)
            .build());
    }

    // Gap paragraph between blocks: an empty line in a small font.
    add(TextTag::builder()
        .name(names::GAP)
        .size_points(6.0)
        .pixels_above_lines(0)
        .pixels_below_lines(0)
        .pixels_inside_wrap(0)
        .build());

    // One tag per nesting level. Hanging indent: the marker sits at
    // `left_margin + indent`, wrapped lines align under the text. Created in
    // ascending order so deeper levels win on priority.
    for depth in 0..names::MAX_LIST_DEPTH {
        let hang = 30;
        // Explicit tab stop: the tab after the marker must land exactly on
        // the hanging indent, or the first line drifts right of the
        // wrapped lines (GTK would use its 8-space default stops).
        let mut tabs = pango::TabArray::new(1, true);
        tabs.set_tab(0, pango::TabAlign::Left, hang);
        add(TextTag::builder()
            .tabs(&tabs)
            .name(names::list(depth))
            .left_margin(hang + 24 * depth as i32 + 4)
            .indent(-hang)
            .pixels_below_lines(3)
            .pixels_inside_wrap(4)
            .justification(gtk::Justification::Left)
            .build());
    }

    add(TextTag::builder()
        .name(names::BOLD)
        .weight(pango::Weight::Bold.into_glib())
        .foreground(theme.bold_fg)
        .build());

    add(TextTag::builder()
        .name(names::ITALIC)
        .style(pango::Style::Italic)
        .foreground(theme.italic_fg)
        .build());

    add(TextTag::builder()
        .name(names::UNDERLINE)
        .underline(pango::Underline::Single)
        .build());

    add(TextTag::builder()
        .name(names::STRIKETHROUGH)
        .strikethrough(true)
        .foreground(theme.strikethrough_fg)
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
        .background(theme.inline_code_bg)
        .foreground(theme.inline_code_fg)
        .build());

    // Code blocks: `paragraph_background` paints the whole line width (not
    // just behind glyphs), so consecutive lines read as one solid block like
    // a <pre>. Wrapping stays on so a long line never makes the whole note
    // scroll sideways.
    add(TextTag::builder()
        .name(names::CODE_BLOCK)
        .family(theme.monospace_family)
        .paragraph_background(theme.code_bg)
        .foreground(theme.code_fg)
        .scale(0.92)
        .left_margin(16)
        .right_margin(16)
        .pixels_above_lines(0)
        .pixels_below_lines(0)
        .pixels_inside_wrap(2)
        .wrap_mode(gtk::WrapMode::WordChar)
        .justification(gtk::Justification::Left)
        .build());

    // Per-token syntax tags, applied *in addition to* `CODE_BLOCK` by
    // `buffer.rs::render_code_block` (see `crate::syntax::highlight`). Only
    // `foreground` is set so `CODE_BLOCK`'s family/background/margins show
    // through unchanged; added *after* `CODE_BLOCK` so they win tag
    // priority on the `foreground` property specifically (GTK resolves a
    // property from the highest-priority tag that sets it; priority here
    // is simply table-insertion order).
    for (name, color) in [
        (names::SYN_COMMENT, theme.syntax.comment),
        (names::SYN_STRING, theme.syntax.string),
        (names::SYN_NUMBER, theme.syntax.number),
        (names::SYN_KEYWORD, theme.syntax.keyword),
        (names::SYN_BOOLEAN, theme.syntax.boolean),
        (names::SYN_CONSTANT, theme.syntax.constant),
        (names::SYN_DECORATOR, theme.syntax.decorator),
        (names::SYN_FUNCTION, theme.syntax.function),
        (names::SYN_BUILTIN, theme.syntax.builtin),
    ] {
        let mut builder = TextTag::builder().name(name).foreground(color);
        if name == names::SYN_COMMENT {
            builder = builder.style(pango::Style::Italic);
        }
        add(builder.build());
    }

    // Top / bottom padding lines of a code block (also hosts the language
    // label).
    add(TextTag::builder()
        .name(names::CODE_PAD)
        .paragraph_background(theme.code_bg)
        .size_points(5.0)
        .left_margin(16)
        .right_margin(16)
        .pixels_above_lines(0)
        .pixels_below_lines(0)
        .pixels_inside_wrap(0)
        .justification(gtk::Justification::Left)
        .build());

    add(TextTag::builder()
        .name(names::CODE_LANG)
        .family(theme.monospace_family)
        .paragraph_background(theme.code_bg)
        .foreground(theme.text_muted)
        .size_points(8.0)
        .left_margin(16)
        .right_margin(16)
        .pixels_above_lines(4)
        .pixels_below_lines(0)
        .pixels_inside_wrap(0)
        .justification(gtk::Justification::Left)
        .build());

    add(TextTag::builder()
        .name(names::LINK)
        .foreground(theme.link.as_str())
        .underline(pango::Underline::Single)
        .build());

    // Quote: indented, softly tinted full-width panel, muted-but-readable
    // text (no italics by default; authors can still use *emphasis*).
    add(TextTag::builder()
        .name(names::BLOCKQUOTE)
        .left_margin(22)
        .right_margin(14)
        .paragraph_background(theme.quote_bg)
        .foreground(theme.quote_fg)
        .pixels_above_lines(2)
        .pixels_below_lines(2)
        .justification(gtk::Justification::Left)
        .build());

    add(TextTag::builder()
        .name(names::MUTED)
        .foreground(theme.text_muted)
        .build());

    add(TextTag::builder()
        .name(names::LIST_MARKER)
        .foreground(theme.list_marker)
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
pub fn get(table: &TextTagTable, name: &str) -> TextTag {
    table.lookup(name).unwrap_or_else(|| {
        panic!("tag {name:?} missing from tag table — renderer/tags.rs have drifted apart")
    })
}
