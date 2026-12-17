//! Color/typography constants matching the reference screenshot (a
//! near-black dark theme with a warm orange accent). This is the single
//! place those values live for the *rendered buffer* (headings, code
//! spans, blockquote rule, link color, highlight background, ...); the
//! surrounding chrome (sidebar, panels, titlebar) is themed separately via
//! CSS in `aletheia-ui/resources/style.css` — the hex values below should
//! match the CSS custom properties there by eye (`--al-accent` etc.); see
//! HANDOFF.md for the plan to generate both from one source instead of
//! keeping two files in sync by hand.
//!
//! All colors are `"#rrggbb"` strings, parsed into [`gdk::RGBA`] on demand
//! by [`Theme::rgba`] rather than stored pre-parsed, since `gdk::RGBA`
//! requires a GTK/GDK context to be meaningfully constructed in some
//! bindings versions and we want this module to stay trivially
//! constructible (e.g. for a future headless "render to plain text /
//! export" path that never touches GDK at all).

#[derive(Clone, Debug)]
pub struct Theme {
    pub text_primary: &'static str,
    pub text_muted: &'static str,
    pub accent: &'static str,
    pub code_bg: &'static str,
    pub code_fg: &'static str,
    pub blockquote_rule: &'static str,
    pub link: &'static str,
    pub highlight_bg: &'static str,
    pub highlight_fg: &'static str,
    pub table_border: &'static str,
    /// Base font size in Pango units-free "points" (as used by
    /// `PangoFontDescription`/`gtk::TextTag::set_size_points`).
    pub base_size_pt: f64,
    pub monospace_family: &'static str,
}

impl Theme {
    /// The app's one and only theme for v0.1. Aletheia is dark-themed by
    /// design per the reference screenshot (not following the OS
    /// light/dark preference) — see HANDOFF.md if a light theme /
    /// system-preference-following becomes a requirement later; the
    /// clean extension point is to make this `fn` take a `ThemeKind` enum
    /// instead of being parameterless.
    pub fn dark() -> Self {
        Self {
            text_primary: "#e9e9e7",
            text_muted: "#8a8a86",
            accent: "#e8744a",
            code_bg: "#1c1c1a",
            code_fg: "#e0b989",
            blockquote_rule: "#3a3a36",
            link: "#e8a07a",
            highlight_bg: "#4a3a20",
            highlight_fg: "#f3dcb8",
            table_border: "#2c2c28",
            base_size_pt: 11.5,
            monospace_family: "JetBrains Mono, Fira Code, DejaVu Sans Mono, monospace",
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
            1 => 2.0,
            2 => 1.6,
            3 => 1.35,
            4 => 1.15,
            5 => 1.05,
            _ => 1.0,
        }
    }
}
