//! Saved state of the text editor: which files are open as tabs, which one
//! is active, where the caret / scroll position was in each, and which
//! spans (if any) are marked hidden from the clipboard. Stored as
//! `~/.config/aletheia/text-editor.json`, separate from the notes UI config.
//! Paths and positions are the bulk of it; a hidden span additionally
//! carries its own text (see [`TabState::hidden_ranges`]) so a reopen can
//! detect the file having changed elsewhere in the meantime — this file is
//! therefore not something to treat as non-sensitive just because the rest
//! of the session data is.

use crate::config::config_dir;
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct TabState {
    pub path: PathBuf,
    /// 0-based line of the caret.
    #[serde(default)]
    pub cursor_line: usize,
    /// 0-based first visible line.
    #[serde(default)]
    pub top_line: usize,
    /// Markdown tabs only: the tab was left in the source editor instead of
    /// the rendered view.
    #[serde(default)]
    pub edit: bool,
    /// `(start, end, text)` for spans marked hidden from the clipboard (see
    /// `doc::Doc::hide_selection`) — editor-only state, the file on disk is
    /// never touched by hiding/unhiding. The text is kept alongside the
    /// offsets (rather than just the offsets) so a reopen can tell whether
    /// the file changed elsewhere in the meantime and, if so, decline to
    /// hide whatever's now sitting at that old offset instead of guessing.
    #[serde(default)]
    pub hidden_ranges: Vec<(i32, i32, String)>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Session {
    #[serde(default)]
    pub tabs: Vec<TabState>,
    #[serde(default)]
    pub active: Option<usize>,
    #[serde(default)]
    pub width: Option<i32>,
    #[serde(default)]
    pub height: Option<i32>,
    #[serde(default)]
    pub maximized: bool,
}

pub fn session_path() -> PathBuf {
    config_dir().join("text-editor.json")
}

impl Session {
    /// A missing or unreadable file yields an empty session.
    pub fn load() -> Self {
        let Ok(text) = std::fs::read_to_string(session_path()) else {
            return Self::default();
        };
        match serde_json::from_str::<Session>(&text) {
            Ok(mut s) => {
                // Files that no longer exist can't be reopened.
                let before = s.tabs.len();
                let active_path = s.active.and_then(|i| s.tabs.get(i)).map(|t| t.path.clone());
                s.tabs.retain(|t| t.path.exists());
                if s.tabs.len() != before {
                    s.active = active_path.and_then(|p| s.tabs.iter().position(|t| t.path == p));
                }
                s
            }
            Err(e) => {
                log::warn!("ignoring unreadable {}: {e}", session_path().display());
                Self::default()
            }
        }
    }

    /// Atomic write (temp file + rename) of the session, skipped when it is
    /// identical to what `last` says was written before. Failures are logged,
    /// never fatal.
    pub fn save_if_changed(&self, last: &mut String) {
        let json = match serde_json::to_string_pretty(self) {
            Ok(j) => j,
            Err(e) => {
                log::warn!("cannot serialize text editor session: {e}");
                return;
            }
        };
        if *last == json {
            return;
        }
        let dir = config_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            log::warn!("cannot create {}: {e}", dir.display());
            return;
        }
        let path = session_path();
        let tmp = path.with_extension("json.tmp");
        match std::fs::write(&tmp, &json).and_then(|_| std::fs::rename(&tmp, &path)) {
            Ok(()) => *last = json,
            Err(e) => log::warn!("cannot save {}: {e}", path.display()),
        }
    }

    /// Was this (Markdown) tab left in the source editor?
    pub fn edit_of(&self, path: &std::path::Path) -> bool {
        self.tabs.iter().any(|t| t.path == path && t.edit)
    }

    pub fn position_of(&self, path: &std::path::Path) -> (usize, usize) {
        self.tabs
            .iter()
            .find(|t| t.path == path)
            .map(|t| (t.cursor_line, t.top_line))
            .unwrap_or((0, 0))
    }

    pub fn hidden_ranges_of(&self, path: &std::path::Path) -> Vec<(i32, i32, String)> {
        self.tabs
            .iter()
            .find(|t| t.path == path)
            .map(|t| t.hidden_ranges.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrips_and_tolerates_missing_fields() {
        let s = Session {
            tabs: vec![TabState {
                path: "/tmp/a.txt".into(),
                cursor_line: 4,
                top_line: 2,
                ..Default::default()
            }],
            active: Some(0),
            ..Default::default()
        };
        let json = serde_json::to_string(&s).unwrap();
        let back: Session = serde_json::from_str(&json).unwrap();
        assert_eq!(back.tabs[0].cursor_line, 4);
        let sparse: Session = serde_json::from_str(r#"{"tabs":[{"path":"/x"}]}"#).unwrap();
        assert_eq!(sparse.tabs[0].top_line, 0);
        assert_eq!(sparse.active, None);
    }
}
