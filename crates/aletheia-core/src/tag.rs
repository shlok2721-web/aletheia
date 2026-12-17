//! The [`Tag`] entity — free-form labels, orthogonal to the notebook tree
//! (a note lives in exactly one notebook but can carry any number of tags;
//! see the "+ Tags" affordance next to the breadcrumb in the editor header
//! of the reference screenshot).

use crate::ids::TagId;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tag {
    pub id: TagId,
    pub name: String,
    /// Optional hex color (`"#e8744a"`) shown as a small dot/chip next to
    /// the tag name in the UI. `None` falls back to the theme's default
    /// accent color.
    pub color: Option<String>,
}

impl Tag {
    pub fn new(name: impl Into<String>) -> Self {
        Self {
            id: TagId::new(),
            name: name.into(),
            color: None,
        }
    }
}
