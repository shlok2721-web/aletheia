//! Aletheia's binary entry point.
//!
//! This file should stay thin: initialization order and where each piece
//! of state lives, nothing else. All actual behaviour lives in the
//! library crates (`aletheia-ui` above all). If you find yourself adding
//! real logic here beyond "call the right thing in the right order",
//! that's usually a sign it belongs in `aletheia-ui` instead.
//!
//! ## Initialization order (do not reorder without understanding why)
//! 1. `env_logger::init()` — so anything below that logs (storage
//!    errors, migration progress) actually goes somewhere.
//! 2. Build the `gtk::Application`. Nothing GTK-related may happen before
//!    this (`gtk::init()` is called implicitly by `Application::new`
//!    internally, as of gtk4-rs; constructing any `gtk::Widget` earlier
//!    would panic).
//! 3. Inside `connect_startup` (fires once, before the first
//!    `connect_activate`): register the icon GResource bundle, then load
//!    the CSS theme. CSS loading needs a `gdk::Display`, which needs a
//!    running application/main loop context — `connect_startup` is the
//!    documented place for exactly this ("one-time setup that needs the
//!    display"), not before `app.run()`.
//! 4. Inside `connect_activate` (fires once per "launch", practically
//!    once for this app since it doesn't support multiple windows yet):
//!    open the database, load the workspace, build `AppState`, build and
//!    present the window. If activate fires again (e.g. a second
//!    `aletheia` invocation handed off to the already-running instance by
//!    GApplication's single-instance behaviour) we currently just build a
//!    second window onto the same `AppState` — see `HANDOFF.md`'s open
//!    questions for whether that's actually the desired behaviour or
//!    whether we should `present()` the existing window instead.

use gtk::{gio, prelude::*};
use std::cell::{Cell, RefCell};
use std::rc::Rc;

const APP_ID: &str = "org.aletheia.Aletheia";
/// The text editor is its own application (own single-instance scope), so
/// `aletheia --text-editor file` never lands in a running notes window and
/// vice versa.
const TEXT_EDITOR_APP_ID: &str = "org.aletheia.Aletheia.TextEditor";
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Make the window / taskbar / alt-tab icon the real Aletheia logo.
///
/// Installed builds find it through the normal hicolor theme; for
/// `cargo run` we additionally point the icon theme at `data/icons` inside
/// the source tree, so the right icon shows up without installing anything.
fn register_app_icon() {
    if let Some(display) = gtk::gdk::Display::default() {
        let theme = gtk::IconTheme::for_display(&display);
        theme.add_search_path(concat!(env!("CARGO_MANIFEST_DIR"), "/data/icons"));
    }
    gtk::Window::set_default_icon_name(APP_ID);
}

fn main() -> glib::ExitCode {
    env_logger::init();
    log::info!("starting Aletheia v{VERSION}");

    // `--text-editor`: multi-tab editor for external files (no notes
    // database, no Markdown rendering). Decided before the application is
    // built because it selects the application id.
    let text_editor = std::env::args().skip(1).any(|a| a == "--text-editor");

    let app = gtk::Application::builder()
        .application_id(if text_editor {
            TEXT_EDITOR_APP_ID
        } else {
            APP_ID
        })
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();

    app.add_main_option(
        "text-editor",
        glib::Char::from(0u8),
        glib::OptionFlags::NONE,
        glib::OptionArg::None,
        "Open the multi-tab text editor for files (no notes database); pass file paths to open them",
        None,
    );

    // `--editUI` (alias `--edit-ui`): live-edit the UI. Creates and opens
    // ~/.config/aletheia/user.css, reloads it on every save, and outlines
    // the draggable pane handles. See `aletheia_ui::style::enter_edit_ui_mode`.
    let edit_ui = Rc::new(Cell::new(false));
    for name in ["editUI", "edit-ui"] {
        app.add_main_option(
            name,
            glib::Char::from(0u8),
            glib::OptionFlags::NONE,
            glib::OptionArg::None,
            "Edit the UI: open and live-reload the user stylesheet (user.css)",
            None,
        );
    }
    {
        let edit_ui = edit_ui.clone();
        app.connect_handle_local_options(move |_, options| {
            if options.contains("editUI") || options.contains("edit-ui") {
                edit_ui.set(true);
            }
            -1 // continue normal startup
        });
    }

    app.connect_startup(|_app| {
        aletheia_icons::register();
        register_app_icon();
        aletheia_ui::style::load();
    });

    // One editor window (tabs, colours, big-file loading, rendered Markdown)
    // shared by `--text-editor` and by plain file opening. Rebuilt if the user
    // closed it, because a destroyed GtkWindow cannot be shown again.
    let editor: Rc<RefCell<Option<Rc<aletheia_ui::texteditor::TextEditorWindow>>>> =
        Rc::default();
    let get_editor = {
        let editor = editor.clone();
        move |app: &gtk::Application| {
            let mut slot = editor.borrow_mut();
            if slot.as_ref().map_or(false, |e| e.is_closed()) {
                *slot = None;
            }
            slot.get_or_insert_with(|| aletheia_ui::texteditor::TextEditorWindow::new(app))
                .clone()
        }
    };

    // Files handed over by the command line, the file manager or `xdg-open`
    // (no flag needed): every file becomes a tab. Markdown files open
    // rendered, Ctrl+E switches to the coloured source editor. The notes
    // database is never touched on this path.
    {
        let get_editor = get_editor.clone();
        app.connect_open(move |app, files, _hint| {
            let paths: Vec<std::path::PathBuf> = files.iter().filter_map(|f| f.path()).collect();
            get_editor(app).open_paths(&paths);
        });
    }

    if text_editor {
        // No files: the saved session (open tabs, active tab, positions) is
        // restored.
        app.connect_activate(move |app| get_editor(app).present());
        return app.run();
    }

    let main_window: Rc<RefCell<Option<gtk::Window>>> = Rc::default();
    app.connect_activate(move |app| {
        // A second launch (GApplication hands it to the running instance)
        // just brings the notes window forward; Markdown viewer windows
        // don't count as "the app is already open".
        if let Some(existing) = main_window.borrow().as_ref() {
            existing.present();
            return;
        }
        let state = match open_workspace() {
            Ok(state) => state,
            Err(e) => {
                log::error!("failed to open workspace database: {e}");
                show_fatal_error_dialog(app, &e.to_string());
                return;
            }
        };

        aletheia_ui::actions::install(app, &state);

        let version_label = format!("v{VERSION}");
        let window = aletheia_ui::AppWindow::new(app, state, &version_label);
        window.window.present();
        *main_window.borrow_mut() = Some(window.window.clone().upcast());
        if edit_ui.get() {
            window.enable_edit_ui();
        }
    });

    app.run()
}

/// Opens (creating on first run) the SQLite database under the per-user
/// data directory and loads it into an in-memory `aletheia_core::Workspace`,
/// wrapped as `aletheia_ui::SharedState`.
fn open_workspace() -> anyhow::Result<aletheia_ui::SharedState> {
    let data_dir = app_data_dir()?;
    std::fs::create_dir_all(&data_dir)?;
    let db_path = data_dir.join("aletheia.db");
    log::info!("opening database at {}", db_path.display());

    let store = aletheia_storage::Store::open(&db_path)?;
    let workspace = store.load_workspace()?;
    Ok(aletheia_ui::AppState::new(store, workspace))
}

fn app_data_dir() -> anyhow::Result<std::path::PathBuf> {
    let base = dirs::data_dir().ok_or_else(|| {
        anyhow::anyhow!("could not determine a per-user data directory for this OS")
    })?;
    Ok(base.join("aletheia"))
}

/// Shown if the database fails to open/migrate — e.g. disk full, a
/// corrupted file, or (see `aletheia_storage::StorageError::SchemaTooNew`)
/// the user downgraded the app over a database written by a newer
/// version. A blocking modal is appropriate here because there is
/// genuinely nothing useful the app can show otherwise (no workspace to
/// render a window around).
fn show_fatal_error_dialog(app: &gtk::Application, message: &str) {
    use gtk::prelude::*;
    let dialog = gtk::AlertDialog::builder()
        .message("Aletheia couldn't open your notes.")
        .detail(message)
        .buttons(["Close"])
        .default_button(0)
        .modal(true)
        .build();
    let app = app.clone();
    dialog.choose(None::<&gtk::Window>, gio::Cancellable::NONE, move |_| {
        app.quit();
    });
}
