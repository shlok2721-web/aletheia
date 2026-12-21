//! # aletheia-ui
//!
//! The GTK4 widget tree: everything the person using Aletheia actually
//! sees. This crate is deliberately the *only* one that depends on
//! `aletheia-storage` and `aletheia-render-gtk` together, composing them
//! with `aletheia-core`'s domain types into the three-column layout from
//! the reference screenshot (`ARCHITECTURE.md` has the full dependency
//! diagram).
//!
//! ## Module map
//! - [`state`] — [`state::AppState`]/[`state::SharedState`], the
//!   `Rc<RefCell<_>>` shared mutable state every panel reads/writes.
//! - [`style`] — loads the app's CSS theme (`resources/style.css`).
//! - [`titlebar`] — the custom titlebar (app name, version badge, window
//!   controls, "+ New Note").
//! - [`sidebar`] — notebook tree (leftmost column).
//! - [`notelist`] — note list for the selected notebook (middle column).
//! - [`search`] — the pure find/replace matching engine (case/whole
//!   word/regex/"any") shared by every find bar in the app; see
//!   `widgets::FindBar` for the GTK widget built on top of it.
//! - [`editor`] — title/breadcrumb/body/toolbar (right column, the most
//!   intricate panel).
//! - [`shortcuts`] — the Settings → Keyboard shortcuts page and its data.
//! - [`widgets`] — small shared widget constructors (`IconButton`,
//!   `version_badge`).
//! - [`actions`] — app-wide `GAction`s (quit, new-note) and accelerators.
//! - [`app_window`] — [`app_window::AppWindow`], which wires the above
//!   into one window and one selection flow.
//!
//! ## Entry point for `aletheia-app`
//! ```no_run
//! # fn example(app: &gtk::Application, store: aletheia_storage::Store, workspace: aletheia_core::Workspace) {
//! aletheia_ui::style::load();
//! aletheia_ui::actions::install(&app, &aletheia_ui::state::AppState::new(store, workspace));
//! # }
//! ```
//! See `aletheia-app/src/main.rs` for the real, complete wiring
//! (GTK/icon/CSS initialization order matters — see that file's comments).

pub mod actions;
pub mod app_window;
pub mod config;
pub mod editor;
pub mod mdfile;
pub mod notelist;
pub mod search;
pub mod settings;
pub mod shortcuts;
pub mod sidebar;
pub mod state;
pub mod style;
pub mod tableedit;
pub mod texteditor;
pub mod titlebar;
pub mod vault;
pub mod widgets;

pub use app_window::AppWindow;
pub use state::{AppState, SharedState};
