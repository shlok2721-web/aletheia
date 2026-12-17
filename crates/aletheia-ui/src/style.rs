//! Styling: the built-in theme, text zoom, and the optional user stylesheet.
//!
//! Three layers, lowest to highest priority:
//! 1. `resources/style.css` — the built-in theme (embedded with
//!    `include_str!`; no GResource step needed for one text file).
//! 2. Text zoom — implemented by scaling GTK's `gtk-xft-dpi` setting rather
//!    than rewriting every font size in the CSS. All of the theme's sizes
//!    are in `pt`, and the rendered-Markdown text tags are sized by Pango,
//!    so a DPI change scales *all* text consistently (titles, breadcrumbs,
//!    note list, editor, preview) with one setter.
//! 3. `~/.config/aletheia/user.css` — optional, hand-edited overrides that
//!    persist across launches (see [`crate::config::user_css_path`]).
//!    `aletheia --editUI` creates a commented template, opens it in your
//!    editor and live-reloads it on every save ([`enter_edit_ui_mode`]).

use crate::config::{self, UiConfig};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};

const STYLE_CSS: &str = include_str!("../resources/style.css");

/// Written to `user.css` the first time `--editUI` runs.
const USER_CSS_TEMPLATE: &str = r#"/*
 * Aletheia user stylesheet.
 *
 * Anything here is loaded on top of the built-in theme every time the app
 * starts, so these tweaks are permanent. Start the app with `--editUI` to
 * have it re-apply this file live whenever you save it.
 *
 * Uncomment and change what you like. Colors (defaults shown):
 */

/* @define-color al_accent       #e8744a; */
/* @define-color al_bg           #0b0b0a; */
/* @define-color al_bg_panel     #121210; */
/* @define-color al_text         #e9e9e7; */

/* Denser / airier note list rows: */
/* .al-note-row { padding: 6px 14px; } */

/* Sidebar rows: */
/* .al-notebook-row { padding: 3px 10px; } */

/* Make the pane drag-handles wider or more visible: */
/* paned > separator { min-width: 7px; } */
"#;

thread_local! {
    static FONT_BASE_DPI: Cell<i32> = const { Cell::new(0) };
    static BUILTIN_PROVIDER: gtk::CssProvider = gtk::CssProvider::new();
    static USER_PROVIDER: gtk::CssProvider = gtk::CssProvider::new();
    static MONITORS: RefCell<Vec<gio::FileMonitor>> = const { RefCell::new(Vec::new()) };
}

/// Call once at startup, after `gtk::init()` and after the default display
/// is available (i.e. from `Application::connect_startup`, not before).
pub fn load() {
    let display =
        gdk::Display::default().expect("no default GdkDisplay — is a display server running?");

    BUILTIN_PROVIDER.with(|p| {
        gtk::style_context_add_provider_for_display(
            &display,
            p,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
    });
    apply_theme(&UiConfig::load());

    // The user stylesheet sits above the built-in theme.
    USER_PROVIDER.with(|p| {
        gtk::style_context_add_provider_for_display(
            &display,
            p,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 10,
        );
    });
    reload_user_css();
}

/// (Re)read `user.css` into its provider. Missing file => no overrides.
/// A syntax error in the file is reported by GTK as a warning and the
/// rest of the file still applies; it can never crash the app.
pub fn reload_user_css() {
    let text = std::fs::read_to_string(config::user_css_path()).unwrap_or_default();
    USER_PROVIDER.with(|p| p.load_from_string(&text));
}

/// Re-apply everything config-driven: editor zoom (DPI) and the generated
/// theme (colors + chrome scale, which depends on the zoom). Cheap enough
/// to call on every settings change.
pub fn apply_ui(cfg: &UiConfig) {
    apply_font_scale(cfg.font_scale);
    apply_theme(cfg);
}

/// Parse `#rrggbb` (already validated by `config::valid_hex`).
fn rgb(hex: &str) -> [f64; 3] {
    let v = u32::from_str_radix(hex.trim_start_matches('#'), 16).unwrap_or(0);
    [
        (v >> 16 & 255) as f64,
        (v >> 8 & 255) as f64,
        (v & 255) as f64,
    ]
}

/// `a` blended `t` of the way toward `b`, as `#rrggbb`.
fn mix(a: &str, b: &str, t: f64) -> String {
    let (a, b) = (rgb(a), rgb(b));
    let c = |i: usize| (a[i] + (b[i] - a[i]) * t).round().clamp(0.0, 255.0) as u32;
    format!("#{:02x}{:02x}{:02x}", c(0), c(1), c(2))
}

/// Built-in theme + user colors + chrome scale, loaded as one provider.
///
/// Colors: the template's `@define-color` block is replaced by one derived
/// from the five configured hex values, then a few per-panel overrides are
/// appended. Scale: font sizes inside the top bar / panel 1 / panel 2
/// (widgets carrying the `al-ui` class) are re-emitted multiplied by
/// `ui_scale / font_scale`; since zoom already scales every font through
/// the DPI, that cancels out, so Ctrl +/- only moves panel 3.
pub fn apply_theme(cfg: &UiConfig) {
    const W: &str = "#ffffff";
    let (a, tb, p1, p2, p3) = (
        &cfg.accent,
        &cfg.bg_topbar,
        &cfg.bg_panel1,
        &cfg.bg_panel2,
        &cfg.bg_panel3,
    );
    let body: String = STYLE_CSS
        .lines()
        .filter(|l| !l.starts_with("@define-color"))
        .collect::<Vec<_>>()
        .join("\n");
    let k = cfg.ui_scale / cfg.font_scale;
    let css = format!(
        "@define-color al_bg {p3}; @define-color al_bg_panel {p2};\n\
         @define-color al_bg_panel_alt {alt}; @define-color al_bg_raised {raised};\n\
         @define-color al_border {bd}; @define-color al_border_soft {bds};\n\
         @define-color al_text #e9e9e7; @define-color al_text_muted #8a8a86;\n\
         @define-color al_text_faint #5a5a56; @define-color al_accent {a};\n\
         @define-color al_accent_soft {soft}; @define-color al_selection_bg {sel};\n\
         @define-color al_danger #d0564a; @define-color al_chip {chip};\n\
         {body}\n\
         .al-titlebar {{ background-color: {tb}; border-bottom-color: {tbb}; min-height: {tbh}px; }}\n\
         .al-icon-rail, .al-sidebar {{ background-color: {p1}; border-right-color: {b1}; }}\n\
         .al-notebook-row:hover {{ background-color: {h1}; }}\n\
         .al-notebook-row.selected {{ background-color: {s1}; }}\n\
         .al-note-list-panel {{ background-color: {p2}; border-right-color: {b2}; }}\n\
         .al-note-list-header, .al-note-row {{ border-bottom-color: {b2s}; }}\n\
         .al-note-row:hover {{ background-color: {h2}; }}\n\
         .al-note-row.selected {{ background-color: {s2}; }}\n\
         .al-note-row.compact {{ padding: 5px 14px 5px 11px; }}\n\
         .al-editor-toolbar {{ background-color: {tool}; }}\n\
         .al-ui {{ font-size: {pct:.1}%; }}\n{scaled}",
        alt = mix(p3, W, 0.04),
        raised = mix(p3, W, 0.07),
        bd = mix(p3, W, 0.10),
        bds = mix(p3, W, 0.05),
        soft = mix(p3, a, 0.25),
        sel = mix(p3, a, 0.10),
        chip = mix(p3, a, 0.08),
        tbb = mix(tb, W, 0.10),
        tbh = (38.0 * cfg.ui_scale).round() as i32,
        b1 = mix(p1, W, 0.10),
        h1 = mix(p1, W, 0.05),
        s1 = mix(p1, a, 0.12),
        b2 = mix(p2, W, 0.10),
        b2s = mix(p2, W, 0.05),
        h2 = mix(p2, W, 0.05),
        s2 = mix(p2, a, 0.12),
        tool = mix(p3, W, 0.04),
        pct = k * 100.0,
        scaled = scaled_font_rules(&body, k),
    );
    BUILTIN_PROVIDER.with(|p| p.load_from_string(&css));
}

/// For every rule with a `pt` font-size, emit the same rule scoped to the
/// chrome roots (`.al-ui`) with the size multiplied by `k`.
fn scaled_font_rules(css: &str, k: f64) -> String {
    let mut plain = String::with_capacity(css.len());
    let mut rest = css;
    while let Some(i) = rest.find("/*") {
        plain.push_str(&rest[..i]);
        rest = rest[i..].split_once("*/").map_or("", |(_, r)| r);
    }
    plain.push_str(rest);

    let mut out = String::new();
    for block in plain.split('}') {
        let Some((sel, body)) = block.split_once('{') else {
            continue;
        };
        if sel.contains('@') || sel.trim_start().starts_with("window.al-window") {
            continue;
        }
        let size = body.split(';').find_map(|d| {
            let v = d
                .trim()
                .strip_prefix("font-size:")?
                .trim()
                .strip_suffix("pt")?;
            v.trim().parse::<f64>().ok()
        });
        let Some(size) = size else { continue };
        let sels: Vec<String> = sel
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .flat_map(|s| [format!(".al-ui {s}"), format!("{s}.al-ui")])
            .collect();
        out.push_str(&format!(
            "{} {{ font-size: {:.2}pt; }}\n",
            sels.join(", "),
            size * k
        ));
    }
    out
}

/// Scale all text in the app. `scale` is a multiplier (1.0 = normal).
pub fn apply_font_scale(scale: f64) {
    let Some(settings) = gtk::Settings::default() else {
        return;
    };
    let base = FONT_BASE_DPI.with(|b| {
        if b.get() <= 0 {
            // Capture the system's DPI before the first change we make.
            let current = settings.gtk_xft_dpi();
            b.set(if current > 0 { current } else { 96 * 1024 });
        }
        b.get()
    });
    settings.set_gtk_xft_dpi(((f64::from(base)) * scale).round() as i32);
}

/// `--editUI`: make manual UI customisation convenient.
///
/// * creates `user.css` (with a commented template) and `ui.conf` if they
///   don't exist yet,
/// * opens `user.css` in the default text editor,
/// * live-reloads `user.css` whenever it is saved,
/// * outlines the pane drag-handles on `window` (CSS class `al-edit-ui`)
///   as a reminder that dragging them is saved automatically.
pub fn enter_edit_ui_mode(window: &gtk::ApplicationWindow, cfg: &config::UiConfig) {
    let dir = config::config_dir();
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("--editUI: cannot create {}: {e}", dir.display());
        return;
    }
    let css_path = config::user_css_path();
    if !css_path.exists() {
        if let Err(e) = std::fs::write(&css_path, USER_CSS_TEMPLATE) {
            log::warn!("--editUI: cannot create {}: {e}", css_path.display());
        }
    }
    if !config::config_path().exists() {
        cfg.save();
    }

    eprintln!("aletheia --editUI");
    eprintln!(
        "  styles : {}   (live-reloaded on save)",
        css_path.display()
    );
    eprintln!(
        "  layout : {}   (pane widths/zoom; written by the app)",
        config::config_path().display()
    );

    window.add_css_class("al-edit-ui");

    let file = gio::File::for_path(&css_path);
    match file.monitor_file(gio::FileMonitorFlags::NONE, gio::Cancellable::NONE) {
        Ok(monitor) => {
            monitor.connect_changed(|_, _, _, _| reload_user_css());
            MONITORS.with(|m| m.borrow_mut().push(monitor));
        }
        Err(e) => log::warn!("--editUI: cannot watch {}: {e}", css_path.display()),
    }

    if let Err(e) = gio::AppInfo::launch_default_for_uri(&file.uri(), gio::AppLaunchContext::NONE) {
        log::warn!(
            "--editUI: could not open an editor for {}: {e}",
            css_path.display()
        );
    }
}
