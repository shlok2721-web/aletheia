//! A small, dependency-light tokenizer used to color the contents of
//! fenced code blocks (and, via [`tags::names`], the raw source editor's
//! own code-block lines) with the palette in [`crate::theme::SyntaxPalette`].
//!
//! ## Why hand-rolled instead of `syntect`/`tree-sitter`
//! This project's own convention (see `aletheia-markdown`, a hand-rolled
//! Markdown parser) is to avoid pulling in a large, slow-to-compile
//! dependency when a focused, well-tested, pure-Rust module covers the
//! cases that actually show up in notes: short snippets, not whole
//! codebases. A single-pass regex scan over five token categories
//! (comment, string, number, keyword, decorator/annotation) plus a
//! "function call" heuristic (`identifier` immediately followed by `(`)
//! covers the overwhelming majority of what reads as "syntax highlighted"
//! to a human at a glance, for every C-like/Python-like/shell-like
//! language, without a grammar file per language. It is deliberately
//! *not* a real lexer: it does not track string escape state across
//! lines, understand nested block comments, or disambiguate `<`/`>` as
//! generics vs. comparisons. Treat it as "good enough for a note", not
//! "correct for a compiler".
//!
//! Real per-language-grammar highlighting (tree-sitter, or GtkSourceView's
//! own `.lang` files via `sourceview5`) remains the documented future
//! upgrade path — see the `sourceview5` note in `aletheia-ui/Cargo.toml` —
//! but this module intentionally uses "GTK4 itself" (plain `GtkTextTag`
//! spans) as requested, with no new runtime dependency beyond `regex`
//! (already a workspace dependency; see `aletheia-ui/src/search.rs` for
//! its other use).

use once_cell::sync::Lazy;
use regex::Regex;

/// One highlighted span, as a byte range into the code string plus which
/// [`crate::theme::SyntaxPalette`] field (by [`tags::names`] tag name) it
/// should be painted with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
    pub category: Category,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Category {
    Comment,
    String,
    Number,
    Keyword,
    Boolean,
    Constant,
    Decorator,
    Function,
    Builtin,
}

impl Category {
    /// The `tags::names` tag name carrying this category's color (see
    /// `tags.rs`, which builds one `TextTag` per variant from
    /// `theme.syntax`).
    pub fn tag_name(self) -> &'static str {
        match self {
            Category::Comment => crate::tags::names::SYN_COMMENT,
            Category::String => crate::tags::names::SYN_STRING,
            Category::Number => crate::tags::names::SYN_NUMBER,
            Category::Keyword => crate::tags::names::SYN_KEYWORD,
            Category::Boolean => crate::tags::names::SYN_BOOLEAN,
            Category::Constant => crate::tags::names::SYN_CONSTANT,
            Category::Decorator => crate::tags::names::SYN_DECORATOR,
            Category::Function => crate::tags::names::SYN_FUNCTION,
            Category::Builtin => crate::tags::names::SYN_BUILTIN,
        }
    }
}

/// Keyword sets. Deliberately coarse (one bucket for control-flow +
/// declaration keywords) rather than per-language-exact; a false positive
/// here (e.g. highlighting `match` in a language that doesn't have it) is
/// harmless since these lists are only ever matched against code actually
/// fenced with that language tag.
fn keywords_for(lang: &str) -> &'static [&'static str] {
    match lang {
        "rust" | "rs" => &[
            "fn", "let", "mut", "pub", "struct", "enum", "impl", "trait", "use", "mod", "crate",
            "self", "Self", "if", "else", "match", "for", "while", "loop", "return", "break",
            "continue", "where", "async", "await", "move", "ref", "dyn", "as", "in", "unsafe",
            "static", "const", "type", "extern", "super",
        ],
        "python" | "py" => &[
            "def", "class", "import", "from", "as", "if", "elif", "else", "for", "while", "in",
            "is", "not", "and", "or", "return", "yield", "pass", "break", "continue", "try",
            "except", "finally", "raise", "with", "lambda", "global", "nonlocal", "async", "await",
            "del", "assert",
        ],
        "javascript" | "js" | "typescript" | "ts" | "jsx" | "tsx" => &[
            "function",
            "const",
            "let",
            "var",
            "if",
            "else",
            "for",
            "while",
            "do",
            "return",
            "break",
            "continue",
            "switch",
            "case",
            "default",
            "try",
            "catch",
            "finally",
            "throw",
            "new",
            "class",
            "extends",
            "super",
            "this",
            "typeof",
            "instanceof",
            "in",
            "of",
            "import",
            "export",
            "from",
            "as",
            "async",
            "await",
            "yield",
            "interface",
            "type",
            "implements",
            "enum",
            "public",
            "private",
            "protected",
            "readonly",
        ],
        "c" | "cpp" | "c++" | "h" | "hpp" | "java" | "go" | "cs" | "csharp" => &[
            "if",
            "else",
            "for",
            "while",
            "do",
            "switch",
            "case",
            "default",
            "break",
            "continue",
            "return",
            "struct",
            "class",
            "enum",
            "public",
            "private",
            "protected",
            "static",
            "const",
            "void",
            "int",
            "char",
            "float",
            "double",
            "bool",
            "typedef",
            "namespace",
            "using",
            "new",
            "delete",
            "try",
            "catch",
            "throw",
            "import",
            "package",
            "func",
            "var",
            "interface",
            "extends",
            "implements",
        ],
        "bash" | "sh" | "shell" | "zsh" => &[
            "if", "then", "else", "elif", "fi", "for", "while", "do", "done", "case", "esac",
            "function", "return", "local", "export", "echo", "in",
        ],
        "sql" => &[
            "select", "from", "where", "insert", "into", "values", "update", "set", "delete",
            "create", "table", "join", "left", "right", "inner", "outer", "on", "group", "by",
            "order", "having", "and", "or", "not", "null", "as", "limit",
        ],
        _ => &[
            "if", "else", "for", "while", "return", "function", "class", "import", "export",
            "const", "let", "var",
        ],
    }
}

fn builtins_for(lang: &str) -> &'static [&'static str] {
    match lang {
        "python" | "py" => &[
            "print", "len", "range", "str", "int", "float", "list", "dict", "set", "tuple", "self",
            "None", "True", "False",
        ],
        "rust" | "rs" => &["println!", "vec!", "format!", "Some", "None", "Ok", "Err"],
        "javascript" | "js" | "typescript" | "ts" | "jsx" | "tsx" => {
            &["console", "undefined", "null", "NaN"]
        }
        _ => &[],
    }
}

/// One shared regex with a named group per category. Built lazily (once
/// per process) since compiling it is the expensive part, not matching.
static TOKEN_RE: Lazy<Regex> = Lazy::new(|| {
    Regex::new(concat!(
        r#"(?P<comment>//[^\n]*|#[^\n]*|/\*[\s\S]*?\*/)"#,
        r#"|(?P<string>"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`)"#,
        r#"|(?P<number>\b0[xXbBoO][0-9a-fA-F_]+\b|\b\d+(?:\.\d+)?(?:[eE][+-]?\d+)?[a-zA-Z_]*\b)"#,
        r#"|(?P<decorator>^[ \t]*[@#]\[[^\]]*\]|@[A-Za-z_][A-Za-z0-9_]*)"#,
        r#"|(?P<boolean>\b(?:true|false|True|False|null|None|nil|undefined|NULL)\b)"#,
        r#"|(?P<function>\b[A-Za-z_][A-Za-z0-9_]*\b)\s*\("#,
        r#"|(?P<word>\b[A-Za-z_][A-Za-z0-9_]*\b)"#
    ))
    .expect("TOKEN_RE is a fixed, unit-tested pattern")
});

/// Tokenize `code` (the fenced block's raw content, e.g. from
/// `Block::CodeBlock { code, .. }`) for the fence's language tag (already
/// lowercased by the caller — see `buffer.rs::render_code_block`).
/// Returns non-overlapping spans in source order; anything not covered by
/// a span keeps the surrounding code-block tag's default color
/// (`theme.code_fg`).
pub fn highlight(lang: &str, code: &str) -> Vec<Span> {
    let keywords = keywords_for(lang);
    let builtins = builtins_for(lang);
    let mut spans = Vec::new();
    for caps in TOKEN_RE.captures_iter(code) {
        let (name, m) = [
            "comment",
            "string",
            "number",
            "decorator",
            "boolean",
            "function",
            "word",
        ]
        .iter()
        .find_map(|n| caps.name(n).map(|m| (*n, m)))
        .expect("one alternative always matches for every overall match");
        let category = match name {
            "comment" => Category::Comment,
            "string" => Category::String,
            "number" => Category::Number,
            "decorator" => Category::Decorator,
            "boolean" => Category::Boolean,
            "function" => Category::Function,
            "word" => {
                let text = m.as_str();
                if keywords.contains(&text) {
                    Category::Keyword
                } else if builtins.contains(&text) {
                    Category::Builtin
                } else {
                    continue; // plain identifier: no tag, keeps default fg
                }
            }
            _ => unreachable!(),
        };
        spans.push(Span {
            start: m.start(),
            end: m.end(),
            category,
        });
    }
    spans
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn highlights_python_basics() {
        let code = "# a comment\ndef greet(name):\n    return \"hi \" + name\n";
        let spans = highlight("python", code);
        let has = |cat: Category, text: &str| {
            spans
                .iter()
                .any(|s| s.category == cat && &code[s.start..s.end] == text)
        };
        assert!(has(Category::Comment, "# a comment"));
        assert!(has(Category::Keyword, "def"));
        assert!(has(Category::Keyword, "return"));
        assert!(has(Category::Function, "greet"));
        assert!(has(Category::String, "\"hi \""));
    }

    #[test]
    fn highlights_rust_numbers_and_booleans() {
        let code = "let x: u32 = 42;\nlet done = true;\n";
        let spans = highlight("rust", code);
        let has = |cat: Category, text: &str| {
            spans
                .iter()
                .any(|s| s.category == cat && &code[s.start..s.end] == text)
        };
        assert!(has(Category::Keyword, "let"));
        assert!(has(Category::Number, "42"));
        assert!(has(Category::Boolean, "true"));
    }

    #[test]
    fn unknown_language_falls_back_without_panicking() {
        let spans = highlight("some-made-up-lang", "whatever(1, 2)");
        assert!(spans.iter().any(|s| s.category == Category::Function));
    }

    #[test]
    fn function_highlight_excludes_whitespace_and_parenthesis() {
        let code = "invoke \t(value)";
        let spans = highlight("unknown", code);
        assert!(spans.iter().any(|span| {
            span.category == Category::Function && &code[span.start..span.end] == "invoke"
        }));
    }
}
