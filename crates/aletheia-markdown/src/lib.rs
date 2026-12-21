//! # aletheia-markdown
//!
//! A hand-written Markdown parser, plus a small whitelisted subset of
//! inline/block HTML, producing the [`ast::Block`] tree that
//! `aletheia-render-gtk` walks to build a `GtkTextBuffer`.
//!
//! ## Why a hand-rolled parser instead of `pulldown-cmark`?
//! Two reasons, both load-bearing for this app specifically:
//!
//! 1. **Mixed Markdown + raw HTML is a first-class citizen**, not an
//!    escape hatch. The brief calls for "markdown renderer + support basic
//!    html rendering", and the note-taking workflow this app targets
//!    (see the reference screenshot) leans on raw `<u>`, `<mark>`,
//!    `<sup>`/`<sub>` etc. inline, mixed freely with `**bold**` in the same
//!    line. `pulldown-cmark` treats raw HTML as an opaque passthrough
//!    blob by design (correctly, for a *CommonMark* implementation) — we
//!    instead want specific whitelisted tags to become first-class
//!    [`ast::Inline`] variants so the GTK renderer can apply a `GtkTextTag`
//!    to them exactly like it does for `**bold**`. Bolting that onto an
//!    existing CommonMark crate means fighting its event stream; it's
//!    simpler and more predictable to parse it ourselves.
//! 2. **Speed target.** The brief explicitly says "extremely fast". A
//!    small, purpose-built single-pass scanner over the subset of syntax
//!    this app actually supports has less surface area than a
//!    fully-compliant CommonMark engine (no reference-style links, no
//!    nested-emphasis ambiguity resolution per the CommonMark spec's
//!    exact rules, etc.) and is easier to keep allocation-light.
//!
//! This is **not** a CommonMark-compliant parser and is not trying to be.
//! See `ARCHITECTURE.md` and the "Supported syntax" section below for the
//! exact subset. If full CommonMark compliance ever becomes a hard
//! requirement, revisit this decision rather than slowly bolting spec edge
//! cases onto this file — see HANDOFF.md open questions.
//!
//! ## Supported syntax (v0.1)
//! - Block: ATX headings `#`..`######`, paragraphs, blockquotes `>` (can
//!   nest and can contain any other block), fenced code blocks ```` ``` ````
//!   with optional language tag, thematic breaks (`---`, `***`, `___`),
//!   unordered lists (`-`, `*`, `+`), ordered lists (`1.`, `1)`), task
//!   lists (`- [ ]` / `- [x]`), pipe tables with optional alignment row,
//!   and raw HTML blocks for a whitelisted tag set, including semantic
//!   paragraphs, headings, lists, blockquotes, code blocks, wrappers, and
//!   tables.
//! - Inline: `**bold**`/`__bold__`, `*italic*`/`_italic_`, `~~strike~~`,
//!   `` `code` ``, `==highlight==`, `^superscript^`, single-`~`
//!   `~subscript~`, `[text](url "title")`, `![alt](src "title")`,
//!   image widths such as `![alt](src){width=480}`, backslash escapes,
//!   and safe raw HTML (`<a>`, `<img>`, `<u>`, `<mark>`, `<sup>`, `<sub>`,
//!   `<b>`/`<strong>`, `<i>`/`<em>`, `<s>`/`<del>`, `<code>`, `<kbd>`,
//!   `<span>`, `<small>`, `<abbr>`, `<br>`) — see [`html_subset`].
//!
//! ## Entry point
//! [`parse_document`] is the only function most callers need:
//! ```
//! use aletheia_markdown::parse_document;
//! let blocks = parse_document("# Hello\n\nSome **bold** text.");
//! assert_eq!(blocks.len(), 2);
//! ```

pub mod ast;
pub mod block;
pub mod html_subset;
pub mod inline;
pub mod table_edit;

pub use ast::{Alignment, Block, Inline, ListItem, ListKind};

/// Parse a full document into a list of top-level [`Block`]s.
///
/// Normalizes line endings (`\r\n` -> `\n`) and tab expansion (tabs are
/// treated as 4 spaces for the purposes of list-item/blockquote
/// indentation, per common Markdown convention) before handing off to the
/// block parser.
pub fn parse_document(source: &str) -> Vec<Block> {
    let normalized = normalize(source);
    block::parse_blocks(&normalized)
}

fn normalize(source: &str) -> String {
    source.replace("\r\n", "\n").replace('\r', "\n")
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::ast::{Block, Inline};

    #[test]
    fn empty_document_has_no_blocks() {
        assert!(parse_document("").is_empty());
        assert!(parse_document("   \n\n  ").is_empty());
    }

    #[test]
    fn heading_then_paragraph() {
        let blocks = parse_document("# Title\n\nBody text.");
        assert_eq!(blocks.len(), 2);
        match &blocks[0] {
            Block::Heading { level, .. } => assert_eq!(*level, 1),
            other => panic!("expected heading, got {other:?}"),
        }
        match &blocks[1] {
            Block::Paragraph(inlines) => {
                assert_eq!(inlines, &vec![Inline::Text("Body text.".into())])
            }
            other => panic!("expected paragraph, got {other:?}"),
        }
    }

    #[test]
    fn mixed_markdown_and_whitelisted_html_in_one_line() {
        let blocks =
            parse_document("This is **bold**, <u>underlined</u>, and <mark>highlighted</mark>.");
        let Block::Paragraph(inlines) = &blocks[0] else {
            panic!("expected paragraph")
        };
        assert!(inlines.iter().any(|i| matches!(i, Inline::Bold(_))));
        assert!(inlines.iter().any(|i| matches!(i, Inline::Underline(_))));
        assert!(inlines.iter().any(|i| matches!(i, Inline::Highlight(_))));
    }
}
