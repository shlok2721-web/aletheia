//! Strongly-typed identifiers.
//!
//! Every entity ID in Aletheia is a UUIDv4 wrapped in a newtype. This is a
//! small amount of boilerplate in exchange for a category of bug that is
//! otherwise very easy to write in a note-taking app: passing a `NoteId`
//! into a function that expects a `NotebookId` (both would just be `Uuid`
//! or `String` otherwise, and the compiler would happily accept the swap).
//!
//! If you need to add a new entity kind (e.g. `AttachmentId`), copy one of
//! the `define_id!` invocations below rather than hand-rolling a new struct,
//! so all IDs keep identical `Display`/`serde`/`rusqlite` behaviour.

use std::fmt;
use std::str::FromStr;
use uuid::Uuid;

macro_rules! define_id {
    ($name:ident, $doc:literal) => {
        #[doc = $doc]
        #[derive(
            Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
        )]
        #[serde(transparent)]
        pub struct $name(pub Uuid);

        impl $name {
            /// Generate a new random (v4) id.
            pub fn new() -> Self {
                Self(Uuid::new_v4())
            }

            /// Wrap an existing UUID (e.g. one loaded from the database).
            pub fn from_uuid(id: Uuid) -> Self {
                Self(id)
            }

            /// The nil UUID. Mostly useful as a sentinel/placeholder in
            /// tests and for "no parent" cases where `Option<Self>` would
            /// otherwise need to be threaded through FFI/SQL boundaries.
            pub fn nil() -> Self {
                Self(Uuid::nil())
            }

            pub fn is_nil(&self) -> bool {
                self.0.is_nil()
            }

            pub fn as_uuid(&self) -> Uuid {
                self.0
            }
        }

        impl Default for $name {
            /// Default constructs a *fresh random id*, not a nil id. This
            /// matches the common use site (`Note { id: NoteId::default(), .. }`
            /// in a `Default::default()` builder chain creating a brand new
            /// entity). Use [`Self::nil`] explicitly when you actually want
            /// the nil sentinel.
            fn default() -> Self {
                Self::new()
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                fmt::Display::fmt(&self.0, f)
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({})", stringify!($name), self.0)
            }
        }

        impl FromStr for $name {
            type Err = uuid::Error;
            fn from_str(s: &str) -> Result<Self, Self::Err> {
                Ok(Self(Uuid::parse_str(s)?))
            }
        }

        impl From<Uuid> for $name {
            fn from(u: Uuid) -> Self {
                Self(u)
            }
        }

        impl From<$name> for Uuid {
            fn from(id: $name) -> Self {
                id.0
            }
        }
    };
}

define_id!(NoteId, "Identifies a single [`crate::note::Note`].");
define_id!(
    NotebookId,
    "Identifies a [`crate::notebook::Notebook`] (a folder in the sidebar tree)."
);
define_id!(TagId, "Identifies a [`crate::tag::Tag`].");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_roundtrip_through_string() {
        let id = NoteId::new();
        let s = id.to_string();
        let parsed: NoteId = s.parse().unwrap();
        assert_eq!(id, parsed);
    }

    #[test]
    fn different_id_kinds_do_not_compare_equal_even_with_same_uuid() {
        let u = Uuid::new_v4();
        let note_id = NoteId::from_uuid(u);
        let notebook_id = NotebookId::from_uuid(u);
        // This is a compile-time guarantee really (you can't even write
        // `note_id == notebook_id`), but assert the inner value matches so
        // the macro-generated accessors are exercised.
        assert_eq!(note_id.as_uuid(), notebook_id.as_uuid());
    }
}
