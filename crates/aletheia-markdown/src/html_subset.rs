//! Safe interpretation rules for raw HTML in notes.
//!
//! Styling-only inline tags are mapped through [`InlineTag`]. Anchors and
//! images are parsed by `inline.rs` into the existing link/image AST nodes.
//! Supported structural tags (paragraphs, headings, lists, blockquotes,
//! code blocks, and tables) are parsed by `block.rs` into ordinary block
//! nodes. Unknown tags remain literal text; attributes are never executed.
//!
//! This is an allowlist, not a general browser engine. There is no
//! `<script>`, `<style>`, `<iframe>`, event-handler execution, or
//! `javascript:` URL support. The GTK renderer never evaluates HTML or CSS
//! supplied by a note.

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
    Code,          // <code>, <kbd>, <samp>
    Transparent,   // <span>, <small>, <big>, <abbr>, <time>, <bdi>, <bdo>
    Break,         // <br>, <br/> -- void element, no closing tag
}

impl InlineTag {
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name.to_ascii_lowercase().as_str() {
            "u" | "ins" => InlineTag::Underline,
            "mark" => InlineTag::Highlight,
            "sup" => InlineTag::Superscript,
            "sub" => InlineTag::Subscript,
            "b" | "strong" => InlineTag::Bold,
            "i" | "em" | "cite" | "dfn" | "var" => InlineTag::Italic,
            "s" | "del" | "strike" => InlineTag::Strikethrough,
            "code" | "kbd" | "samp" => InlineTag::Code,
            "span" | "small" | "big" | "abbr" | "time" | "bdi" | "bdo" => InlineTag::Transparent,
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

/// A minimal block-tag classification retained for compatibility with the
/// parser's HTML subset module. Complex block structures (tables and
/// container elements) are parsed by `block.rs` into ordinary Markdown AST
/// nodes; this enum currently names the standalone horizontal rule.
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
