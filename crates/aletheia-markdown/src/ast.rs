//! The parsed document tree. `aletheia-render-gtk` is the primary
//! consumer: it walks this tree once per (re)render and emits text +
//! `GtkTextTag` spans into a `GtkTextBuffer`. Nothing in this module knows
//! about GTK.

/// A block-level element. Blocks stack vertically; most variants hold
/// either raw [`Inline`] runs (headings, paragraphs, table cells) or
/// nested `Block`s (blockquotes, list items).
#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading {
        level: u8, // 1..=6
        inline: Vec<Inline>,
    },
    Paragraph(Vec<Inline>),
    BlockQuote(Vec<Block>),
    List {
        kind: ListKind,
        /// `true` if no item's source contained a blank line (affects
        /// whether the renderer adds inter-item paragraph spacing).
        tight: bool,
        items: Vec<ListItem>,
    },
    CodeBlock {
        lang: Option<String>,
        code: String,
    },
    ThematicBreak,
    Table {
        alignment: Vec<Alignment>,
        header: Vec<Vec<Inline>>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    /// A raw HTML block consisting only of whitelisted tags (see
    /// [`crate::html_subset`]). Anything containing a non-whitelisted tag
    /// is instead kept as a literal [`Block::Paragraph`] of escaped text,
    /// never executed/rendered as markup — see
    /// `html_subset::sanitize_block`.
    HtmlBlock(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ListKind {
    Unordered,
    Ordered { start: u64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alignment {
    None,
    Left,
    Center,
    Right,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListItem {
    pub blocks: Vec<Block>,
    /// `Some(checked)` for a task-list item (`- [ ]` / `- [x]`), `None`
    /// for a plain list item.
    pub checked: Option<bool>,
}

/// An inline (within-a-line) element. Container variants
/// (`Bold`/`Italic`/...) hold nested inlines so formatting can combine,
/// e.g. `**bold _and italic_**` parses as
/// `Bold([Text("bold "), Italic([Text("and italic")])])`.
#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(String),
    Bold(Vec<Inline>),
    Italic(Vec<Inline>),
    Underline(Vec<Inline>),
    Strikethrough(Vec<Inline>),
    Highlight(Vec<Inline>),
    Superscript(Vec<Inline>),
    Subscript(Vec<Inline>),
    /// Inline code span. Deliberately holds a plain `String`, not nested
    /// inlines — Markdown code spans never re-interpret their contents as
    /// Markdown, and that's also true for the whitelisted-HTML subset.
    Code(String),
    Link {
        text: Vec<Inline>,
        href: String,
        title: Option<String>,
    },
    Image {
        alt: String,
        src: String,
        title: Option<String>,
        /// Optional display width in logical pixels. This is Aletheia's
        /// lightweight image-size extension: `![alt](src){width=480}`.
        width: Option<u32>,
        /// Horizontal shift from the centred position, in logical pixels
        /// (`{width=480 x=-120}`). 0 = centred.
        offset_x: i32,
    },
    /// A hard line break (`<br>`, or a line ending with two-or-more
    /// trailing spaces, or a line ending with `\`).
    LineBreak,
}

impl Block {
    /// Convenience used by tests and by the renderer's "is this list tight"
    /// heuristics: true for blocks that carry no visible content at all.
    pub fn is_empty_paragraph(&self) -> bool {
        matches!(self, Block::Paragraph(inlines) if inlines.is_empty())
    }
}
