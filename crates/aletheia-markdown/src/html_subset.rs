//! The whitelist of raw HTML tags Aletheia understands, and the mapping
//! from "tag name" to the [`crate::ast::Inline`]/[`crate::ast::Block`]
//! constructor it becomes.
//!
//! **Security / correctness note:** this is a whitelist, not a sanitizer
//! bolted onto a general HTML parser. Any tag not listed in
//! [`InlineTag::from_name`] or [`BlockTag::from_name`] is *not* rendered as
//! markup at all — the raw `<...>` text is emitted as literal [`Inline::Text`]
//! instead (see `inline::scan_html_tag`'s fallback). There is no `<script>`,
//! `<style>`, `<iframe>`, event-handler-attribute, or `javascript:` URL
//! support anywhere in this crate, and none should be added: this app
//! renders into a `GtkTextBuffer` via `aletheia-render-gtk`, which has no
//! script execution engine to begin with, but keeping the parser itself
//! refusing to recognize those tags means a future renderer backend
//! (e.g. an optional HTML export) inherits the same safety property for
//! free.

/// Inline-level whitelisted tags and the semantic meaning they carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InlineTag {
    Underline,     // <u>
    Highlight,     // <mark>
    Superscript,   // <sup>
    Subscript,     // <sub>
    Bold,          // <b>, <strong>
    Italic,        // <i>, <em>
    Strikethrough, // <s>, <del>, <strike>
    Code,          // <code>, <kbd>
    Break,         // <br>, <br/> -- void element, no closing tag
}

impl InlineTag {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "u" => InlineTag::Underline,
            "mark" => InlineTag::Highlight,
            "sup" => InlineTag::Superscript,
            "sub" => InlineTag::Subscript,
            "b" | "strong" => InlineTag::Bold,
            "i" | "em" => InlineTag::Italic,
            "s" | "del" | "strike" => InlineTag::Strikethrough,
            "code" | "kbd" => InlineTag::Code,
            "br" => InlineTag::Break,
            _ => return None,
        })
    }

    /// Whether this tag is a void element (no matching closing tag, e.g.
    /// `<br>`) as opposed to a container (`<u>...</u>`).
    pub fn is_void(self) -> bool {
        matches!(self, InlineTag::Break)
    }
}

/// Block-level whitelisted tags. Currently only used to recognise an
/// isolated `<br>`-less divider; most "HTML blocks" users paste in a notes
/// app are actually just inline tags on their own line, which the inline
/// scanner already handles within a `Paragraph`. This is kept as its own
/// enum (rather than folded into `InlineTag`) because block-level HTML
/// semantics (e.g. an eventual `<details>`/`<summary>` collapsible section)
/// are expected to diverge from inline tags as the app grows — see
/// HANDOFF.md.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockTag {
    HorizontalRule, // <hr>
}

impl BlockTag {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "hr" => BlockTag::HorizontalRule,
            _ => return None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_known_tags_case_insensitively() {
        assert_eq!(InlineTag::from_name("U"), Some(InlineTag::Underline));
        assert_eq!(InlineTag::from_name("Mark"), Some(InlineTag::Highlight));
        assert_eq!(InlineTag::from_name("STRONG"), Some(InlineTag::Bold));
    }

    #[test]
    fn rejects_unknown_or_dangerous_tags() {
        assert_eq!(InlineTag::from_name("script"), None);
        assert_eq!(InlineTag::from_name("iframe"), None);
        assert_eq!(InlineTag::from_name("style"), None);
        assert_eq!(InlineTag::from_name("div"), None);
    }
}
