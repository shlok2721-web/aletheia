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

pub const DEFAULT_ACCENT: &str = "#e8744a";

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
            accent: "#e8744a".into(),
            bg_topbar: "#0b0b0a".into(),
            bg_panel1: "#0b0b0a".into(),
            bg_panel2: "#121210".into(),
            bg_panel3: "#0b0b0a".into(),
            accent_panel1: DEFAULT_ACCENT.into(),
            accent_panel2: DEFAULT_ACCENT.into(),
            accent_panel3: DEFAULT_ACCENT.into(),
        }
    }
}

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
             accent_panel3={}\n",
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
        let cfg = UiConfig::parse("accent=#33aaff\n");
        assert_eq!(cfg.accent_panel1, "#33aaff");
        assert_eq!(cfg.accent_panel3, "#33aaff");
        let cfg = UiConfig::parse("accent=#33aaff\naccent_panel2=#112233\n");
        assert_eq!(cfg.accent_panel1, "#33aaff");
        assert_eq!(cfg.accent_panel2, "#112233");
    }
}
