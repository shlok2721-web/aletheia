//! Color/typography constants for the rendered buffer (headings, code
//! spans, blockquote rule, link color, highlight background, ...) *and*,
//! since the "Obsidian Warm" pass, the full syntax-highlighting + editor-
//! chrome palette used by [`crate::scheme`] to generate a GtkSourceView
//! style scheme at runtime (see that module for *why* GtkSourceView
//! instead of hand-rolled `GtkTextTag`s for code/markdown source
//! highlighting).
//!
//! `Theme` used to hold only the handful of colors the markdown *preview*
//! renderer (`buffer.rs`/`tags.rs`) needed. It now also holds every color
//! a *source* editor needs (line numbers, selection, cursor, diagnostics,
//! per-token syntax colors, ...) so that **one Rust struct is the single
//! source of truth for both**: the preview's `GtkTextTag`s are built from
//! it directly (as before), and `scheme::generate_scheme_xml` serializes
//! it into a GtkSourceView `<style-scheme>` XML document that is written
//! to disk and loaded at runtime (see `scheme.rs`) — the "one source
//! instead of keeping files in sync by hand" plan mentioned in
//! HANDOFF.md, extended to cover the new source-editor surface too.

#[derive(Clone, Debug)]
pub struct Theme {
    pub text_primary: &'static str,
    pub text_muted: &'static str,
    pub accent: String,
    pub code_bg: &'static str,
    pub code_fg: &'static str,
    pub blockquote_rule: &'static str,
    pub link: String,
    pub highlight_bg: &'static str,
    pub highlight_fg: &'static str,
    pub table_border: &'static str,
    /// Blockquote panel background / text.
    pub quote_bg: &'static str,
    pub quote_fg: &'static str,
    /// Base font size in Pango units-free "points" (as used by
    /// `PangoFontDescription`/`gtk::TextTag::set_size_points`).
    pub base_size_pt: f64,
    pub monospace_family: &'static str,

    // --- Markdown preview, per-element (new in the Obsidian Warm pass) ----
    /// Index 0 = H1 .. index 5 = H6.
    pub heading_colors: [&'static str; 6],
    pub bold_fg: &'static str,
    pub italic_fg: &'static str,
    pub strikethrough_fg: &'static str,
    pub inline_code_fg: &'static str,
    pub inline_code_bg: &'static str,
    pub list_marker: &'static str,
    pub horizontal_rule: &'static str,

    /// Editor chrome: applies to both the plain `GtkTextView` preview (via
    /// CSS, see `scheme::chrome_css`) and the `sourceview5::View` source
    /// editor (via the generated style scheme).
    pub editor: EditorChrome,
    /// Per-token syntax colors, shared by every language GtkSourceView
    /// highlights (its `.lang` files map tokens like `string`/`keyword`
    /// onto a small set of *style IDs* such as `def:string`; we map our
    /// named fields onto those same style IDs in `scheme.rs`).
    pub syntax: SyntaxPalette,
    pub diagnostics: Diagnostics,
}

#[derive(Clone, Debug)]
pub struct EditorChrome {
    pub background: &'static str,
    pub foreground: &'static str,
    pub line_numbers: &'static str,
    pub active_line_number: &'static str,
    pub current_line_background: &'static str,
    pub selection_background: &'static str,
    pub selection_foreground: &'static str,
    pub cursor: &'static str,
    pub bracket_matching: &'static str,
    pub indent_guides: &'static str,
    pub search_highlight: &'static str,
}

#[derive(Clone, Debug)]
pub struct SyntaxPalette {
    pub keyword: &'static str,
    pub function: &'static str,
    pub string: &'static str,
    pub number: &'static str,
    pub comment: &'static str,
    pub class: &'static str,
    pub type_: &'static str,
    pub operator: &'static str,
    pub constant: &'static str,
    pub decorator: &'static str,
    pub variable: &'static str,
    pub parameter: &'static str,
    pub builtin: &'static str,
    pub boolean: &'static str,
    pub property: &'static str,
    pub punctuation: &'static str,
    pub escape_character: &'static str,
    pub regex: &'static str,
}

#[derive(Clone, Debug)]
pub struct Diagnostics {
    pub error: &'static str,
    pub warning: &'static str,
    pub info: &'static str,
    pub success: &'static str,
}

impl Theme {
    /// The app's original dark theme (reference screenshot). Kept as the
    /// fallback / `ThemeKind::Dark` option now that [`Theme::obsidian_warm`]
    /// exists as a second, user-requested palette — see `ThemeKind` below
    /// for how a user picks between the two (and future ones) at runtime.
    pub fn dark() -> Self {
        Self {
            text_primary: "#ededef",
            text_muted: "#9b9ba1",
            accent: "#d9905a".into(),
            code_bg: "#17171a",
            code_fg: "#e2cdb0",
            blockquote_rule: "#34343a",
            link: "#e6b48f".into(),
            highlight_bg: "#4a4024",
            highlight_fg: "#f4e6c4",
            table_border: "#2a2a2f",
            quote_bg: "#131316",
            quote_fg: "#b6b6bc",
            base_size_pt: 12.0,
            monospace_family:
                "JetBrains Mono, Cascadia Mono, Fira Code, DejaVu Sans Mono, monospace",

            heading_colors: [
                "#ededef", "#ededef", "#ededef", "#ededef", "#ededef", "#ededef",
            ],
            bold_fg: "#ededef",
            italic_fg: "#ededef",
            strikethrough_fg: "#9b9ba1",
            inline_code_fg: "#e2cdb0",
            inline_code_bg: "#17171a",
            list_marker: "#d9905a",
            horizontal_rule: "#34343a",

            editor: EditorChrome {
                background: "#0d0d0f",
                foreground: "#ededef",
                line_numbers: "#55534f",
                active_line_number: "#d9905a",
                current_line_background: "#151518",
                selection_background: "#39302b",
                selection_foreground: "#f4ede3",
                cursor: "#d9905a",
                bracket_matching: "#534334",
                indent_guides: "#24211e",
                search_highlight: "#514126",
            },
            syntax: SyntaxPalette {
                keyword: "#c5a3c9",
                function: "#83bdb0",
                string: "#d0b77e",
                number: "#d99a76",
                comment: "#777d78",
                class: "#d99a91",
                type_: "#d99a91",
                operator: "#b7b1aa",
                constant: "#d7ad86",
                decorator: "#b6a1d5",
                variable: "#ededef",
                parameter: "#c5c0b8",
                builtin: "#91b6cf",
                boolean: "#d99a76",
                property: "#a8b9a5",
                punctuation: "#a9a29a",
                escape_character: "#83bdb0",
                regex: "#c5a3c9",
            },
            diagnostics: Diagnostics {
                error: "#d77c79",
                warning: "#d4ad70",
                info: "#85b6cf",
                success: "#83bdb0",
            },
        }
    }

    /// The dark theme recolored with a user accent (`#rrggbb`); links get
    /// a lighter tint of it. Invalid input keeps the default accent.
    pub fn dark_with_accent(accent: &str) -> Self {
        let mut t = Self::dark();
        if let Ok(c) = gdk::RGBA::parse(accent) {
            let tint = |v: f32| ((v + (1.0 - v) * 0.3) * 255.0).round() as u8;
            t.link = format!(
                "#{:02x}{:02x}{:02x}",
                tint(c.red()),
                tint(c.green()),
                tint(c.blue())
            );
            t.accent = accent.to_string();
        }
        t
    }

    /// The "Obsidian Warm" palette supplied by the user: a near-black,
    /// warm-neutral theme with a distinct hue per syntax category (violet
    /// keywords, teal functions, warm amber strings/numbers, ...). Unlike
    /// [`Theme::dark`], every value here (including the markdown preview
    /// colors) is driven by the same named palette that `scheme.rs`
    /// serializes for the source editor, so the preview and the raw
    /// Markdown/code source view always match.
    pub fn obsidian_warm() -> Self {
        Self {
            text_primary: "#D6D0C8",
            text_muted: "#9b9ba1",
            accent: "#E5C18C".into(),
            code_bg: "#000000",
            code_fg: "#A6C49A",
            blockquote_rule: "#514A42",
            link: "#85B6CF".into(),
            highlight_bg: "#514126",
            highlight_fg: "#F4EDE3",
            table_border: "#24211E",
            quote_bg: "#11100F",
            quote_fg: "#A69A8B",
            base_size_pt: 12.0,
            monospace_family:
                "JetBrains Mono, Cascadia Mono, Fira Code, DejaVu Sans Mono, monospace",

            heading_colors: [
                "#E5C18C", "#DDBA91", "#D7B5A0", "#C5A3C9", "#83BDB0", "#A8B9A5",
            ],
            bold_fg: "#E8E0D5",
            italic_fg: "#D7B5C9",
            strikethrough_fg: "#777D78",
            inline_code_fg: "#A6C49A",
            inline_code_bg: "#000000",
            list_marker: "#D7AD86",
            horizontal_rule: "#514A42",

            editor: EditorChrome {
                background: "#000000",
                foreground: "#D6D0C8",
                line_numbers: "#55534F",
                active_line_number: "#D7AD86",
                current_line_background: "#11100F",
                selection_background: "#39302B",
                selection_foreground: "#F4EDE3",
                cursor: "#E5C18C",
                bracket_matching: "#534334",
                indent_guides: "#24211E",
                search_highlight: "#514126",
            },
            syntax: SyntaxPalette {
                keyword: "#C5A3C9",
                function: "#83BDB0",
                string: "#D0B77E",
                number: "#D99A76",
                comment: "#777D78",
                class: "#D99A91",
                type_: "#D99A91",
                operator: "#B7B1AA",
                constant: "#D7AD86",
                decorator: "#B6A1D5",
                variable: "#D6D0C8",
                parameter: "#C5C0B8",
                builtin: "#91B6CF",
                boolean: "#D99A76",
                property: "#A8B9A5",
                punctuation: "#A9A29A",
                escape_character: "#83BDB0",
                regex: "#C5A3C9",
            },
            diagnostics: Diagnostics {
                error: "#D77C79",
                warning: "#D4AD70",
                info: "#85B6CF",
                success: "#83BDB0",
            },
        }
    }

    pub fn rgba(hex: &str) -> gdk::RGBA {
        gdk::RGBA::parse(hex).unwrap_or_else(|_| {
            log::warn!("invalid theme color literal {hex:?}, falling back to white");
            gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)
        })
    }

    /// Heading font sizes, index 0 = H1 .. index 5 = H6, expressed as a
    /// multiplier of `base_size_pt` (matching the reference screenshot's
    /// bold, clearly-stepped heading sizes in the "Instruction" note body).
    pub fn heading_scale(level: u8) -> f64 {
        match level {
            1 => 1.85,
            2 => 1.5,
            3 => 1.25,
            4 => 1.12,
            5 => 1.0,
            _ => 0.95,
        }
    }
}

/// Which built-in palette is active. Persisted in `UiConfig` (see
/// `aletheia-ui/src/config.rs`) as a plain string so the enum can grow
/// without a migration. The generated scheme file on disk (see
/// `scheme.rs`) is also the escape hatch for a user who wants to hand-edit
/// colors beyond what these two presets offer and reload at runtime.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ThemeKind {
    Dark,
    ObsidianWarm,
}

impl ThemeKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ThemeKind::Dark => "dark",
            ThemeKind::ObsidianWarm => "obsidian-warm",
        }
    }

    pub fn from_name(s: &str) -> Self {
        match s {
            "obsidian-warm" => ThemeKind::ObsidianWarm,
            _ => ThemeKind::Dark,
        }
    }

    pub fn resolve(self) -> Theme {
        match self {
            ThemeKind::Dark => Theme::dark(),
            ThemeKind::ObsidianWarm => Theme::obsidian_warm(),
        }
    }
}
