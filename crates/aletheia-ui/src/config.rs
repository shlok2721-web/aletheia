//! Persistent, per-user UI settings: pane widths, which panes are
//! collapsed, and the text zoom level.
//!
//! Stored as a tiny `key=value` text file (`ui.conf`) in the per-user
//! config directory (`~/.config/aletheia/` on Linux), next to an optional
//! hand-edited `user.css` (see [`crate::style`] and the `--editUI` flag).
//! A hand-rolled format keeps this crate free of extra dependencies and
//! lets a person tweak values in any text editor:
//!
//! ```text
//! # Aletheia UI settings
//! sidebar_width=230
//! notelist_width=280
//! sidebar_collapsed=false
//! notelist_collapsed=false
//! font_scale=1.00
//! ```
//!
//! Unknown keys and unparsable values are ignored (the default is kept),
//! and every value is clamped to a sane range, so a bad edit can never
//! make the UI unusable.

use std::path::PathBuf;

pub const MIN_SIDEBAR_WIDTH: i32 = 160;
pub const MAX_SIDEBAR_WIDTH: i32 = 700;
pub const MIN_NOTELIST_WIDTH: i32 = 200;
pub const MAX_NOTELIST_WIDTH: i32 = 900;

pub const MIN_FONT_SCALE: f64 = 0.6;
pub const MAX_FONT_SCALE: f64 = 3.0;
pub const FONT_SCALE_STEP: f64 = 0.1;
pub const MIN_UI_SCALE: f64 = 0.7;
pub const MAX_UI_SCALE: f64 = 1.6;

pub const DEFAULT_ACCENT: &str = "#d9905a";

/// Bumped whenever the built-in palette is redesigned. A `ui.conf` written
/// by an older revision has its colours reset to the new defaults once (so
/// the redesign actually shows up); later hand edits are then respected.
pub const THEME_REV: u32 = 2;

/// Reading-column presets for the editor (0 = use the full pane width).
pub const CONTENT_WIDTHS: [(i32, &str); 4] = [
    (0, "Full"),
    (1240, "Wide"),
    (1040, "Medium"),
    (860, "Narrow"),
];
pub const DEFAULT_CONTENT_WIDTH: i32 = 1040;
pub const DEFAULT_TOPBAR_HEIGHT: i32 = 44;
pub const MIN_TOPBAR_HEIGHT: i32 = 32;
pub const MAX_TOPBAR_HEIGHT: i32 = 84;

/// Horizontal alignment of rendered headings / body text.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum TextAlign {
    #[default]
    Left,
    Center,
    Right,
    Justify,
}

impl TextAlign {
    pub const ALL: [TextAlign; 4] = [
        TextAlign::Left,
        TextAlign::Center,
        TextAlign::Right,
        TextAlign::Justify,
    ];

    pub fn key(self) -> &'static str {
        match self {
            TextAlign::Left => "left",
            TextAlign::Center => "center",
            TextAlign::Right => "right",
            TextAlign::Justify => "justify",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TextAlign::Left => "Left",
            TextAlign::Center => "Center",
            TextAlign::Right => "Right",
            TextAlign::Justify => "Justify",
        }
    }

    pub fn from_key(s: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|a| a.key() == s.trim())
    }

    /// The GTK justification for text blocks.
    pub fn justification(self) -> gtk::Justification {
        match self {
            TextAlign::Left => gtk::Justification::Left,
            TextAlign::Center => gtk::Justification::Center,
            TextAlign::Right => gtk::Justification::Right,
            TextAlign::Justify => gtk::Justification::Fill,
        }
    }

    /// `xalign` for single-line widgets (justify has no meaning there).
    pub fn xalign(self) -> f32 {
        match self {
            TextAlign::Center => 0.5,
            TextAlign::Right => 1.0,
            _ => 0.0,
        }
    }

    pub fn halign(self) -> gtk::Align {
        match self {
            TextAlign::Center => gtk::Align::Center,
            TextAlign::Right => gtk::Align::End,
            _ => gtk::Align::Start,
        }
    }
}

/// `#rrggbb` only (what the settings panel and `ui.conf` accept).
pub fn valid_hex(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].bytes().all(|b| b.is_ascii_hexdigit())
}

#[derive(Clone, Debug, PartialEq)]
pub struct UiConfig {
    pub sidebar_width: i32,
    pub notelist_width: i32,
    pub sidebar_collapsed: bool,
    pub notelist_collapsed: bool,
    /// Multiplier applied to every font size in the app (1.0 = default).
    pub font_scale: f64,
    /// Size of the chrome (top bar + panels 1 and 2); panel 3 only follows
    /// `font_scale` (Ctrl +/-).
    pub ui_scale: f64,
    /// Panel 2 as one compact line per note (title + time).
    pub notelist_compact: bool,
    pub accent: String,
    pub bg_topbar: String,
    pub bg_panel1: String,
    pub bg_panel2: String,
    pub bg_panel3: String,
    /// Per-panel accents (panel 1 folders, 2 notes, 3 editor). They follow
    /// `accent` until edited individually in the settings window.
    pub accent_panel1: String,
    pub accent_panel2: String,
    pub accent_panel3: String,
    /// Alignment of H1-H6 (and the note title) in the rendered preview.
    pub heading_align: TextAlign,
    /// Alignment of paragraphs in the rendered preview.
    pub text_align: TextAlign,
    /// Max width of the editor's reading column in px (0 = full width).
    pub content_width: i32,
    /// Height of the top bar in px (drag its bottom edge, or Settings).
    pub topbar_height: i32,
    /// The note that was open when the app last closed (as a UUID string;
    /// kept as a plain `String` here rather than `aletheia_core::NoteId` so
    /// this crate doesn't need that dependency just to round-trip one id).
    /// On the next launch this is what reopens, instead of landing on
    /// "Quick Access" every time — see `app_window::restore_last_session`.
    /// `None` until a note has ever been opened, or if the saved note no
    /// longer exists.
    pub last_opened_note: Option<String>,
    /// Which built-in palette is active (`"dark"` / `"obsidian-warm"`), as
    /// `aletheia_render_gtk::ThemeKind::as_str()`. Unknown values fall
    /// back to the default rather than erroring, same as every other
    /// field here.
    pub theme_name: String,
    /// Which match-mode buttons the find bar shows, as a comma-separated list
    /// of ids from [`SEARCH_TOGGLES`]. Hidden modes are never active.
    pub search_toggles: String,
}

/// Every find-bar match mode: `(id, button label, settings title, hint)`.
/// `i` (plain case-insensitive) is the default and has no id: it is simply
/// "no case mode selected".
pub const SEARCH_TOGGLES: [(&str, &str, &str, &str); 7] = [
    (
        "aa",
        "Aa",
        "Exact case (Aa)",
        "Match the query's exact upper/lower case.",
    ),
    (
        "u",
        "U",
        "UPPERCASE only (U)",
        "Match only where the found text is ALL CAPS.",
    ),
    (
        "l",
        "l",
        "lowercase only (l)",
        "Match only where the found text is all lowercase.",
    ),
    (
        "w",
        "W",
        "Whole word (W)",
        "Standalone match. For symbols too: `##` is not found inside `###`.",
    ),
    (
        "ww",
        "WW",
        "Spaced (WW)",
        "Whitespace (or start/end of text) on both sides of the match.",
    ),
    (
        "re",
        ".*",
        "Regular expression",
        "Treat the query as a regex.",
    ),
    (
        "all",
        "All",
        "Anywhere (All)",
        "Ignore W / WW / regex: find the text anywhere, even inside other characters.",
    ),
];

pub const DEFAULT_SEARCH_TOGGLES: &str = "aa,u,l,w,ww,re,all";

impl UiConfig {
    /// Whether the find bar should show the button with this id.
    pub fn search_toggle_on(&self, id: &str) -> bool {
        self.search_toggles.split(',').any(|t| t.trim() == id)
    }

    pub fn set_search_toggle(&mut self, id: &str, on: bool) {
        let list: Vec<&str> = SEARCH_TOGGLES
            .iter()
            .map(|t| t.0)
            .filter(|t| {
                if *t == id {
                    on
                } else {
                    self.search_toggle_on(t)
                }
            })
            .collect();
        self.search_toggles = list.join(",");
    }
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            sidebar_width: 230,
            notelist_width: 280,
            sidebar_collapsed: false,
            notelist_collapsed: false,
            font_scale: 1.0,
            ui_scale: 1.0,
            notelist_compact: false,
            accent: DEFAULT_ACCENT.into(),
            bg_topbar: "#0a0a0b".into(),
            bg_panel1: "#0a0a0b".into(),
            bg_panel2: "#121214".into(),
            bg_panel3: "#0a0a0b".into(),
            accent_panel1: DEFAULT_ACCENT.into(),
            accent_panel2: DEFAULT_ACCENT.into(),
            accent_panel3: DEFAULT_ACCENT.into(),
            heading_align: TextAlign::Left,
            text_align: TextAlign::Left,
            content_width: DEFAULT_CONTENT_WIDTH,
            topbar_height: DEFAULT_TOPBAR_HEIGHT,
            last_opened_note: None,
            theme_name: DEFAULT_THEME.into(),
            search_toggles: DEFAULT_SEARCH_TOGGLES.into(),
        }
    }
}

/// Default palette: "Obsidian Warm" (see `aletheia_render_gtk::Theme::obsidian_warm`).
pub const DEFAULT_THEME: &str = "obsidian-warm";

/// `~/.config/aletheia` (or the platform equivalent).
pub fn config_dir() -> PathBuf {
    glib::user_config_dir().join("aletheia")
}

pub fn config_path() -> PathBuf {
    config_dir().join("ui.conf")
}

/// Optional user stylesheet, loaded on top of the built-in theme.
pub fn user_css_path() -> PathBuf {
    config_dir().join("user.css")
}

impl UiConfig {
    /// Load from disk; a missing/unreadable file yields the defaults.
    pub fn load() -> Self {
        match std::fs::read_to_string(config_path()) {
            Ok(text) => Self::parse(&text),
            Err(_) => Self::default(),
        }
    }

    pub fn parse(text: &str) -> Self {
        let mut cfg = Self::default();
        let mut seen_panel_accent = [false; 3];
        let mut theme_rev = 0u32;
        for line in text.lines() {
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let Some((key, value)) = line.split_once('=') else {
                continue;
            };
            let (key, value) = (key.trim(), value.trim());
            match key {
                "sidebar_width" => {
                    if let Ok(v) = value.parse() {
                        cfg.sidebar_width = v;
                    }
                }
                "notelist_width" => {
                    if let Ok(v) = value.parse() {
                        cfg.notelist_width = v;
                    }
                }
                "sidebar_collapsed" => {
                    if let Ok(v) = value.parse() {
                        cfg.sidebar_collapsed = v;
                    }
                }
                "notelist_collapsed" => {
                    if let Ok(v) = value.parse() {
                        cfg.notelist_collapsed = v;
                    }
                }
                "font_scale" => {
                    if let Ok(v) = value.parse() {
                        cfg.font_scale = v;
                    }
                }
                "ui_scale" => {
                    if let Ok(v) = value.parse() {
                        cfg.ui_scale = v;
                    }
                }
                "notelist_compact" => {
                    if let Ok(v) = value.parse() {
                        cfg.notelist_compact = v;
                    }
                }
                "search_toggles" => {
                    let known: Vec<&str> = value
                        .split(',')
                        .map(str::trim)
                        .filter(|t| SEARCH_TOGGLES.iter().any(|k| k.0 == *t))
                        .collect();
                    cfg.search_toggles = known.join(",");
                }
                "theme_rev" => {
                    if let Ok(v) = value.parse() {
                        theme_rev = v;
                    }
                }
                "heading_align" => {
                    if let Some(v) = TextAlign::from_key(value) {
                        cfg.heading_align = v;
                    }
                }
                "text_align" => {
                    if let Some(v) = TextAlign::from_key(value) {
                        cfg.text_align = v;
                    }
                }
                "topbar_height" => {
                    if let Ok(v) = value.parse() {
                        cfg.topbar_height = v;
                    }
                }
                "content_width" => {
                    if let Ok(v) = value.parse() {
                        cfg.content_width = v;
                    }
                }
                "last_opened_note" => {
                    // Validated for shape only (it must at least parse as a
                    // `NoteId`); whether it still names an existing note is
                    // checked against the workspace at startup (see
                    // `app_window::restore_last_session`).
                    if value.parse::<aletheia_core::NoteId>().is_ok() {
                        cfg.last_opened_note = Some(value.to_string());
                    }
                }
                "theme_name" => {
                    // Accept any value here (unlike `last_opened_note`'s
                    // UUID check) — `ThemeKind::from_name` already treats
                    // an unrecognized string as "fall back to Dark", so a
                    // typo or a future-version theme name can never be a
                    // parse error, just a silent fallback.
                    cfg.theme_name = value.to_string();
                }
                "accent" | "bg_topbar" | "bg_panel1" | "bg_panel2" | "bg_panel3"
                | "accent_panel1" | "accent_panel2" | "accent_panel3"
                    if valid_hex(value) =>
                {
                    let v = value.to_ascii_lowercase();
                    match key {
                        "accent" => cfg.accent = v,
                        "bg_topbar" => cfg.bg_topbar = v,
                        "bg_panel1" => cfg.bg_panel1 = v,
                        "bg_panel2" => cfg.bg_panel2 = v,
                        "bg_panel3" => cfg.bg_panel3 = v,
                        "accent_panel1" => {
                            seen_panel_accent[0] = true;
                            cfg.accent_panel1 = v;
                        }
                        "accent_panel2" => {
                            seen_panel_accent[1] = true;
                            cfg.accent_panel2 = v;
                        }
                        _ => {
                            seen_panel_accent[2] = true;
                            cfg.accent_panel3 = v;
                        }
                    }
                }
                _ => {}
            }
        }
        // A file from before the palette redesign: take the new colours once.
        if theme_rev < THEME_REV {
            let d = Self::default();
            cfg.accent = d.accent;
            cfg.bg_topbar = d.bg_topbar;
            cfg.bg_panel1 = d.bg_panel1;
            cfg.bg_panel2 = d.bg_panel2;
            cfg.bg_panel3 = d.bg_panel3;
            cfg.accent_panel1 = d.accent_panel1;
            cfg.accent_panel2 = d.accent_panel2;
            cfg.accent_panel3 = d.accent_panel3;
            seen_panel_accent = [true; 3];
        }
        // Older files only know `accent`: panels inherit it.
        for (seen, panel) in seen_panel_accent.iter().zip([
            &mut cfg.accent_panel1,
            &mut cfg.accent_panel2,
            &mut cfg.accent_panel3,
        ]) {
            if !seen {
                *panel = cfg.accent.clone();
            }
        }
        cfg.clamp();
        cfg
    }

    pub fn serialize(&self) -> String {
        format!(
            "# Aletheia UI settings (written by the app; safe to edit by hand).\n\
             sidebar_width={}\n\
             notelist_width={}\n\
             sidebar_collapsed={}\n\
             notelist_collapsed={}\n\
             font_scale={:.2}\n\
             ui_scale={:.2}\n\
             notelist_compact={}\n\
             accent={}\n\
             bg_topbar={}\n\
             bg_panel1={}\n\
             bg_panel2={}\n\
             bg_panel3={}\n\
             accent_panel1={}\n\
             accent_panel2={}\n\
             accent_panel3={}\n\
             heading_align={}\n\
             text_align={}\n\
             content_width={}\n\
             topbar_height={}\n\
             last_opened_note={}\n\
             theme_name={}\n\
             search_toggles={}\n\
             theme_rev={}\n",
            self.sidebar_width,
            self.notelist_width,
            self.sidebar_collapsed,
            self.notelist_collapsed,
            self.font_scale,
            self.ui_scale,
            self.notelist_compact,
            self.accent,
            self.bg_topbar,
            self.bg_panel1,
            self.bg_panel2,
            self.bg_panel3,
            self.accent_panel1,
            self.accent_panel2,
            self.accent_panel3,
            self.heading_align.key(),
            self.text_align.key(),
            self.content_width,
            self.topbar_height,
            self.last_opened_note.as_deref().unwrap_or(""),
            self.theme_name,
            self.search_toggles,
            THEME_REV,
        )
    }

    /// Write to disk atomically (temp file + rename) so a crash mid-write
    /// can't leave a truncated config behind. Failures are logged, never
    /// fatal — losing a pane width is not worth interrupting the user.
    pub fn save(&self) {
        let dir = config_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::warn!("cannot create config dir {}: {e}", dir.display());
            return;
        }
        let path = config_path();
        let tmp = path.with_extension("conf.tmp");
        let result =
            std::fs::write(&tmp, self.serialize()).and_then(|_| std::fs::rename(&tmp, &path));
        if let Err(e) = result {
            log::warn!("cannot save UI config to {}: {e}", path.display());
        }
    }

    pub fn clamp(&mut self) {
        self.sidebar_width = self
            .sidebar_width
            .clamp(MIN_SIDEBAR_WIDTH, MAX_SIDEBAR_WIDTH);
        self.notelist_width = self
            .notelist_width
            .clamp(MIN_NOTELIST_WIDTH, MAX_NOTELIST_WIDTH);
        self.font_scale = if self.font_scale.is_finite() {
            self.font_scale.clamp(MIN_FONT_SCALE, MAX_FONT_SCALE)
        } else {
            1.0
        };
        self.content_width = if self.content_width <= 0 {
            0
        } else {
            self.content_width.clamp(560, 2400)
        };
        self.topbar_height = self
            .topbar_height
            .clamp(MIN_TOPBAR_HEIGHT, MAX_TOPBAR_HEIGHT);
        self.ui_scale = if self.ui_scale.is_finite() {
            self.ui_scale.clamp(MIN_UI_SCALE, MAX_UI_SCALE)
        } else {
            1.0
        };
    }

    /// Change the zoom by `delta` steps (`+1` = bigger), rounded to one
    /// decimal so repeated +/- never accumulates float error.
    pub fn zoom_by(&mut self, steps: i32) {
        let v = self.font_scale + FONT_SCALE_STEP * f64::from(steps);
        self.font_scale = (v * 10.0).round() / 10.0;
        self.clamp();
    }

    pub fn reset_zoom(&mut self) {
        self.font_scale = 1.0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let cfg = UiConfig {
            sidebar_width: 321,
            notelist_width: 411,
            sidebar_collapsed: true,
            notelist_collapsed: false,
            font_scale: 1.3,
            ui_scale: 1.2,
            notelist_compact: true,
            accent: "#33aaff".into(),
            accent_panel1: "#112233".into(),
            accent_panel2: "#445566".into(),
            accent_panel3: "#778899".into(),
            heading_align: TextAlign::Center,
            text_align: TextAlign::Justify,
            content_width: 860,
            ..UiConfig::default()
        };
        assert_eq!(UiConfig::parse(&cfg.serialize()), cfg);
    }

    #[test]
    fn garbage_is_ignored_and_values_clamped() {
        let cfg =
            UiConfig::parse("sidebar_width=99999\nnotelist_width=abc\nfont_scale=0\nnope\n#x=1");
        assert_eq!(cfg.sidebar_width, MAX_SIDEBAR_WIDTH);
        assert_eq!(cfg.notelist_width, UiConfig::default().notelist_width);
        assert_eq!(cfg.font_scale, MIN_FONT_SCALE);
    }

    #[test]
    fn zoom_steps_are_stable() {
        let mut cfg = UiConfig::default();
        for _ in 0..7 {
            cfg.zoom_by(1);
        }
        for _ in 0..7 {
            cfg.zoom_by(-1);
        }
        assert_eq!(cfg.font_scale, 1.0);
    }

    #[test]
    fn panel_accents_inherit_the_main_accent_in_old_files() {
        let cfg = UiConfig::parse("theme_rev=2\naccent=#33aaff\n");
        assert_eq!(cfg.accent_panel1, "#33aaff");
        assert_eq!(cfg.accent_panel3, "#33aaff");
        let cfg = UiConfig::parse("theme_rev=2\naccent=#33aaff\naccent_panel2=#112233\n");
        assert_eq!(cfg.accent_panel1, "#33aaff");
        assert_eq!(cfg.accent_panel2, "#112233");
    }

    #[test]
    fn old_palette_is_reset_once() {
        let cfg = UiConfig::parse("accent=#33aaff\nbg_panel2=#000000\nsidebar_width=300\n");
        assert_eq!(cfg.accent, DEFAULT_ACCENT);
        assert_eq!(cfg.bg_panel2, UiConfig::default().bg_panel2);
        assert_eq!(cfg.sidebar_width, 300);
        let cfg = UiConfig::parse("theme_rev=2\nbg_panel2=#000000\n");
        assert_eq!(cfg.bg_panel2, "#000000");
    }

    #[test]
    fn alignment_round_trips() {
        for a in TextAlign::ALL {
            assert_eq!(TextAlign::from_key(a.key()), Some(a));
        }
        assert_eq!(TextAlign::from_key("nonsense"), None);
    }
}
