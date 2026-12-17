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

#[derive(Clone, Debug, PartialEq)]
pub struct UiConfig {
    pub sidebar_width: i32,
    pub notelist_width: i32,
    pub sidebar_collapsed: bool,
    pub notelist_collapsed: bool,
    /// Multiplier applied to every font size in the app (1.0 = default).
    pub font_scale: f64,
}

impl Default for UiConfig {
    fn default() -> Self {
        Self {
            sidebar_width: 230,
            notelist_width: 280,
            sidebar_collapsed: false,
            notelist_collapsed: false,
            font_scale: 1.0,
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
                _ => {}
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
             font_scale={:.2}\n",
            self.sidebar_width,
            self.notelist_width,
            self.sidebar_collapsed,
            self.notelist_collapsed,
            self.font_scale,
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
}
