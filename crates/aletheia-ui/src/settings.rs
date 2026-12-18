//! Settings window with two pages (sidebar on the left):
//! - **General** — accent + per-element background colors (hex), chrome
//!   scale and the compact note list. Every change applies live and is
//!   saved to `ui.conf` immediately (the file is a few hundred bytes).
//! - **Keyboard shortcuts** — the searchable list from [`crate::shortcuts`].

use crate::config::{valid_hex, UiConfig, MAX_UI_SCALE, MIN_UI_SCALE};
use crate::state::SharedState;
use crate::style;
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

/// Which page the window should show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    General,
    Shortcuts,
}

impl Page {
    fn name(self) -> &'static str {
        match self {
            Page::General => "general",
            Page::Shortcuts => "shortcuts",
        }
    }
}

thread_local! {
    static OPEN: RefCell<Option<(gtk::Window, gtk::Stack)>> = const { RefCell::new(None) };
}

type Field = (&'static str, fn(&mut UiConfig) -> &mut String);

const FIELDS: [Field; 8] = [
    ("Accent (all panels)", |c| &mut c.accent),
    ("Top bar", |c| &mut c.bg_topbar),
    ("Panel 1 (folders)", |c| &mut c.bg_panel1),
    ("Panel 2 (notes)", |c| &mut c.bg_panel2),
    ("Panel 3 (editor)", |c| &mut c.bg_panel3),
    ("Accent · panel 1", |c| &mut c.accent_panel1),
    ("Accent · panel 2", |c| &mut c.accent_panel2),
    ("Accent · panel 3", |c| &mut c.accent_panel3),
];

/// Index of the first per-panel accent row in [`FIELDS`].
const PANEL_ACCENT_ROW: usize = 5;

fn to_hex(c: &gdk::RGBA) -> String {
    let b = |v: f32| (v * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.red()), b(c.green()), b(c.blue()))
}

/// Open (or raise) the settings window. `on_list_change` rebuilds panel 2
/// after the compact toggle.
pub fn open(parent: &gtk::Window, state: &SharedState, on_list_change: Rc<dyn Fn()>) {
    open_page(parent, state, on_list_change, Page::General);
}

/// Like [`open`], but shows `page` (also when the window is already open).
pub fn open_page(
    parent: &gtk::Window,
    state: &SharedState,
    on_list_change: Rc<dyn Fn()>,
    page: Page,
) {
    if let Some((w, stack)) = OPEN.with(|o| o.borrow().clone()) {
        stack.set_visible_child_name(page.name());
        w.present();
        return;
    }
    let win = gtk::Window::builder()
        .title("Settings")
        .transient_for(parent)
        .default_width(720)
        .default_height(560)
        .resizable(true)
        .build();
    let grid = gtk::Grid::builder()
        .row_spacing(10)
        .column_spacing(12)
        .margin_top(16)
        .margin_bottom(16)
        .margin_start(16)
        .margin_end(16)
        .build();

    let apply = {
        let state = state.clone();
        move |f: &dyn Fn(&mut UiConfig)| {
            let mut ui = state.ui.borrow_mut();
            f(&mut ui);
            ui.clamp();
            style::apply_ui(&ui);
            ui.save();
        }
    };
    let apply = Rc::new(apply);
    // Keeps (entry, button) pairs so "Reset" can refresh them.
    let pairs: Rc<RefCell<Vec<(gtk::Entry, gtk::ColorDialogButton)>>> = Rc::default();

    for (row, (label, field)) in FIELDS.iter().enumerate() {
        let row = row as i32;
        grid.attach(
            &gtk::Label::builder()
                .label(*label)
                .halign(gtk::Align::Start)
                .hexpand(true)
                .build(),
            0,
            row,
            1,
            1,
        );
        let current = field(&mut state.ui.borrow_mut()).clone();
        let entry = gtk::Entry::builder()
            .text(&current)
            .max_length(7)
            .width_chars(8)
            .build();
        let button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
        button.set_rgba(&gdk::RGBA::parse(&current).unwrap_or(gdk::RGBA::BLACK));
        grid.attach(&entry, 1, row, 1, 1);
        grid.attach(&button, 2, row, 1, 1);

        let is_main_accent = row == 0;
        let pairs2 = pairs.clone();
        let (field, apply2, button2) = (*field, apply.clone(), button.clone());
        entry.connect_changed(move |e| {
            let t = e.text().to_ascii_lowercase();
            let cls: &[&str] = if valid_hex(&t) { &[] } else { &["error"] };
            e.set_css_classes(cls);
            if valid_hex(&t) {
                if let Ok(c) = gdk::RGBA::parse(&t) {
                    if to_hex(&button2.rgba()) != t {
                        button2.set_rgba(&c);
                    }
                }
                apply2(&|c| *field(c) = t.clone());
                // The main accent cascades into the per-panel accents.
                if is_main_accent {
                    for (entry, _) in pairs2.borrow().iter().skip(PANEL_ACCENT_ROW) {
                        entry.set_text(&t);
                    }
                }
            }
        });
        let entry2 = entry.clone();
        button.connect_rgba_notify(move |b| {
            let h = to_hex(&b.rgba());
            if entry2.text().to_ascii_lowercase() != h {
                entry2.set_text(&h);
            }
        });
        pairs.borrow_mut().push((entry, button));
    }

    let mut row = FIELDS.len() as i32;
    grid.attach(
        &gtk::Label::builder()
            .label("Interface size")
            .halign(gtk::Align::Start)
            .build(),
        0,
        row,
        1,
        1,
    );
    let scale = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        MIN_UI_SCALE,
        MAX_UI_SCALE,
        0.05,
    );
    scale.set_value(state.ui.borrow().ui_scale);
    scale.set_width_request(160);
    scale.set_draw_value(true);
    scale.set_value_pos(gtk::PositionType::Right);
    {
        let apply = apply.clone();
        scale.connect_value_changed(move |s| {
            let v = (s.value() * 20.0).round() / 20.0;
            apply(&|c| c.ui_scale = v);
        });
    }
    grid.attach(&scale, 1, row, 2, 1);

    row += 1;
    grid.attach(
        &gtk::Label::builder()
            .label("Compact note list")
            .halign(gtk::Align::Start)
            .build(),
        0,
        row,
        1,
        1,
    );
    let sw = gtk::Switch::builder()
        .active(state.ui.borrow().notelist_compact)
        .halign(gtk::Align::End)
        .build();
    {
        let apply = apply.clone();
        sw.connect_active_notify(move |s| {
            let on = s.is_active();
            apply(&|c| c.notelist_compact = on);
            on_list_change();
        });
    }
    grid.attach(&sw, 1, row, 2, 1);

    row += 1;
    let hint = gtk::Label::builder()
        .label("Editor text size: Ctrl +  /  Ctrl −  /  Ctrl 0   ·   All shortcuts: Ctrl /")
        .css_classes(["dim-label"])
        .halign(gtk::Align::Start)
        .build();
    grid.attach(&hint, 0, row, 3, 1);

    row += 1;
    let reset = gtk::Button::with_label("Reset colors & size");
    {
        let (apply, pairs, scale) = (apply.clone(), pairs.clone(), scale.clone());
        reset.connect_clicked(move |_| {
            let d = UiConfig::default();
            // Entries apply themselves; set them from the defaults.
            for ((_, field), (entry, _)) in FIELDS.iter().zip(pairs.borrow().iter()) {
                let mut d = d.clone();
                entry.set_text(field(&mut d));
            }
            scale.set_value(1.0);
            apply(&|c| c.ui_scale = 1.0);
        });
    }
    grid.attach(&reset, 0, row, 3, 1);

    // --- pages --------------------------------------------------------------
    let general = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&grid)
        .build();
    let stack = gtk::Stack::builder().hexpand(true).vexpand(true).build();
    stack.add_titled(&general, Some(Page::General.name()), "General");
    stack.add_titled(
        &crate::shortcuts::build_page(),
        Some(Page::Shortcuts.name()),
        "Keyboard shortcuts",
    );
    stack.set_visible_child_name(page.name());

    let sidebar = gtk::StackSidebar::builder().stack(&stack).build();
    sidebar.set_width_request(190);
    let root = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    root.append(&sidebar);
    root.append(&gtk::Separator::new(gtk::Orientation::Vertical));
    root.append(&stack);

    win.set_child(Some(&root));
    win.connect_close_request(|w| {
        OPEN.with(|o| o.borrow_mut().take());
        w.destroy();
        glib::Propagation::Stop
    });
    OPEN.with(|o| *o.borrow_mut() = Some((win.clone(), stack.clone())));
    win.present();
}
