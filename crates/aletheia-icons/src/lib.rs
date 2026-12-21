//! # aletheia-icons
//!
//! Embeds the Helix icon pack supplied for this project (52 monochrome
//! SVGs in `assets/icons/svg/`, 51 of them with an accent-colored
//! (`#E8744A`-ish orange) counterpart in `assets/icons/svg-accent/`) as a
//! compiled [GResource](https://docs.gtk.org/gio/struct.Resource.html)
//! bundle baked into the binary, and exposes a typed [`IconName`] so
//! `aletheia-ui` never spells out a resource path by hand (a typo in a
//! string literal resource path fails silently/at runtime; a typo in an
//! enum variant fails at compile time).
//!
//! ## Why two colored variants instead of runtime recoloring?
//! GTK's usual "symbolic icon" recoloring (the 4-colour scheme used by
//! `-symbolic.svg` icons in the GNOME icon theme) is built for
//! success/warning/error/foreground semantic states, not for an arbitrary
//! accent color swap, and reimplementing SVG recoloring at runtime (e.g.
//! via librsvg stylesheet overrides) is extra complexity this app doesn't
//! need: the icon pack already ships pre-recolored pairs, one flat gray
//! (`svg/`, the resting/inactive look) and one flat accent orange
//! (`svg-accent/`, the selected/active/hover look — see the orange
//! active-state icons in the reference screenshot's titlebar and
//! sidebar). [`IconName::resource_path`] just picks between the two
//! baked-in files; see `aletheia-ui::widgets::IconButton` for the widget
//! that swaps between them on state change.
//!
//! ## Usage
//! ```no_run
//! aletheia_icons::register(); // once, at app startup
//! let path = aletheia_icons::IconName::Bold.resource_path(aletheia_icons::IconVariant::Default);
//! // let image = gtk::Image::from_resource(&path);
//! ```

use std::fmt;

/// Must be called once, early in `main()`, before any code tries to load
/// an icon resource (e.g. before building any window). Idempotent-safe to
/// call more than once per process, but there is no reason to.
pub fn register() {
    gio::resources_register_include!("aletheia-icons.gresource").expect(
        "failed to register aletheia-icons GResource bundle — this is a packaging/build bug, \
         not a user-facing condition, so panicking here (at startup, before any window exists) \
         is preferable to limping along with a UI full of missing-icon placeholders",
    );
}

/// The two colorways every icon (except [`IconName::AppLogo`]) ships in.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IconVariant {
    /// Flat `#E4E4E4`-on-transparent — the resting/inactive look used for
    /// unselected sidebar rows, toolbar buttons that aren't toggled on, etc.
    Default,
    /// Flat accent-orange — the selected/active/hover look (matches the
    /// app's accent color; see `aletheia-ui/resources/style.css` for the
    /// corresponding CSS color variable, which should be kept in sync with
    /// this icon variant's actual color by eye when either changes).
    Accent,
}

/// GResource base path every icon lives under. Exposed so `aletheia-ui`'s
/// CSS (which references some of these same files as `-gtk-icon-source`/
/// background images) and `aletheia-app`'s own resource bundle can agree
/// on the namespace without hardcoding the string twice.
pub const RESOURCE_BASE: &str = "/org/aletheia/Aletheia/icons";

/// The "ALETHEIA" wordmark graphic used in the titlebar in place of a plain
/// text label. Capped at 256px wide in the source asset itself (the
/// titlebar only ever displays it smaller than that, but 256px is enough
/// resolution to stay crisp on a 4K/HiDPI display without shipping a much
/// heavier file). Not run through [`IconName`]: that machinery is for the
/// monochrome icon pack's default/accent SVG recoloring, which doesn't
/// apply to this flat, full-color PNG.
pub const WORDMARK_RESOURCE: &str = "/org/aletheia/Aletheia/icons/wordmark.png";

/// Display-sized 60x20 version of [`WORDMARK_RESOURCE`] for the titlebar.
pub const TITLEBAR_WORDMARK_RESOURCE: &str = "/org/aletheia/Aletheia/icons/wordmark-titlebar.png";

macro_rules! icon_enum {
    ($($variant:ident => $file:literal),+ $(,)?) => {
        /// Every icon available in the pack. Variant names are the
        /// PascalCase form of the SVG file's kebab-case name
        /// (`align-left.svg` -> `AlignLeft`).
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub enum IconName {
            $($variant),+
        }

        impl IconName {
            /// All icons, for anything that needs to enumerate them (e.g.
            /// an icon-picker dialog for custom notebook icons).
            pub const ALL: &'static [IconName] = &[$(IconName::$variant),+];

            fn file_stem(self) -> &'static str {
                match self {
                    $(IconName::$variant => $file),+
                }
            }
        }
    };
}

icon_enum! {
    AlignLeft    => "align-left",
    AllNotes     => "all-notes",
    AppLogo      => "app-logo",
    Blockquote   => "blockquote",
    Bold         => "bold",
    Calendar     => "calendar",
    ChevronDown  => "chevron-down",
    ChevronLeft  => "chevron-left",
    ChevronRight => "chevron-right",
    ChevronUp    => "chevron-up",
    Close        => "close",
    Code         => "code",
    CodeBlock    => "code-block",
    CollapseAll  => "collapse-all",
    Command      => "command",
    Divider      => "divider",
    Eye          => "eye",
    Folder       => "folder",
    FolderOpen   => "folder-open",
    Frame        => "frame",
    Fullscreen   => "fullscreen",
    Heading      => "heading",
    Highlighter  => "highlighter",
    History      => "history",
    Indent       => "indent",
    Info         => "info",
    Italic       => "italic",
    Link         => "link",
    ListBullet   => "list-bullet",
    ListOrdered  => "list-ordered",
    ListTask     => "list-task",
    Maximize     => "maximize",
    Minimize     => "minimize",
    Outdent      => "outdent",
    OutlineList  => "outline-list",
    Pin          => "pin",
    Plus         => "plus",
    Redo         => "redo",
    Search       => "search",
    Settings     => "settings",
    SortLeft     => "sort-left",
    SortRight    => "sort-right",
    Star         => "star",
    Strikethrough => "strikethrough",
    Subscript    => "subscript",
    Superscript  => "superscript",
    Sync         => "sync",
    Table        => "table",
    Tag          => "tag",
    TextColor    => "text-color",
    Underline    => "underline",
    Undo         => "undo",
}

impl IconName {
    /// `AppLogo` has no accent-colored counterpart (see
    /// `assets/icons/svg-accent/`'s contents vs. `svg/`'s); requesting
    /// `IconVariant::Accent` for it silently falls back to `Default`
    /// rather than pointing at a resource that doesn't exist.
    pub fn resource_path(self, variant: IconVariant) -> String {
        let effective_variant = if self == IconName::AppLogo {
            IconVariant::Default
        } else {
            variant
        };
        let dir = match effective_variant {
            IconVariant::Default => "svg",
            IconVariant::Accent => "svg-accent",
        };
        format!("{RESOURCE_BASE}/{dir}/{}.svg", self.file_stem())
    }
}

impl fmt::Display for IconName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.file_stem())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resource_path_shape() {
        assert_eq!(
            IconName::Bold.resource_path(IconVariant::Default),
            "/org/aletheia/Aletheia/icons/svg/bold.svg"
        );
        assert_eq!(
            IconName::Bold.resource_path(IconVariant::Accent),
            "/org/aletheia/Aletheia/icons/svg-accent/bold.svg"
        );
    }

    #[test]
    fn app_logo_has_no_accent_variant_and_falls_back() {
        assert_eq!(
            IconName::AppLogo.resource_path(IconVariant::Accent),
            IconName::AppLogo.resource_path(IconVariant::Default),
        );
    }

    #[test]
    fn all_contains_every_variant_exactly_once() {
        use std::collections::HashSet;
        let set: HashSet<_> = IconName::ALL.iter().collect();
        assert_eq!(set.len(), IconName::ALL.len());
        assert_eq!(IconName::ALL.len(), 52);
    }
}
