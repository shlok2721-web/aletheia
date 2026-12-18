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
