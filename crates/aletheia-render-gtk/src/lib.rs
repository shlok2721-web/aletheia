//! # aletheia-render-gtk
//!
//! The bridge between `aletheia-markdown`'s parsed AST and GTK4's
//! `GtkTextBuffer`. See [`buffer::MarkdownBuffer`] for the main type and
//! its module docs for the rendering strategy and current limitations
//! (tables are native GTK grids and images are native GTK pictures attached
//! through text child anchors; images load asynchronously and expose a drag
//! handle whose size is saved in the Markdown source).
//!
//! ## A note on testing this crate
//! Unlike `aletheia-core` and `aletheia-markdown`, most of what lives here
//! constructs real GTK objects (`TextTag`, `TextBuffer`), which requires
//! `gtk::init()` to have run (GTK4 initializes its type system lazily but
//! needs an explicit init call, and in a CI environment without a display
//! server that in turn needs a virtual framebuffer, e.g. `xvfb-run`). We
//! deliberately do **not** add `#[test]`s here that construct
//! `MarkdownBuffer` directly, to keep `cargo test --workspace` runnable on
//! a plain headless machine with no display at all (which is exactly the
//! environment these crates were originally authored in — see
//! HANDOFF.md). Instead:
//! - All *parsing* logic is tested in `aletheia-markdown` (pure data, no
//!   GTK).
//! - All *tag construction/styling* logic here should be kept simple
//!   enough to review by eye (it's mostly a declarative list of
//!   `TextTag::builder()` calls in `tags.rs`).
//! - If this crate grows real rendering logic worth unit testing in
//!   isolation (e.g. the table column-width algorithm in `buffer.rs`),
//!   factor that specific piece out into a plain function taking/returning
//!   non-GTK types first (like [`buffer::plain_text`] already is,
//!   internally) so it *can* be tested without `gtk::init()`.
//! - End-to-end "does a real note render correctly" testing happens by
//!   running the app (`aletheia-app`) and looking at it — this is, after
//!   all, a UI-fidelity-critical project; nothing substitutes for eyes on
//!   the actual rendered widget.

pub mod buffer;
pub mod layout;
pub mod scheme;
pub mod syntax;
pub mod tags;
pub mod theme;

pub use buffer::{MarkdownBuffer, TableEditHooks, TableRef};
pub use theme::{Theme, ThemeKind};
