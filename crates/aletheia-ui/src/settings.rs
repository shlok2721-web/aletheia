//! Settings window: accent + per-element background colors (hex), chrome
//! scale and the compact note list. Every change applies live and is saved
//! to `ui.conf` immediately (the file is a few hundred bytes).

use crate::config::{valid_hex, UiConfig, MAX_UI_SCALE, MIN_UI_SCALE};
use crate::state::SharedState;
use crate::style;
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

thread_local! {
    static OPEN: RefCell<Option<gtk::Window>> = const { RefCell::new(None) };
}

type Field = (&'static str, fn(&mut UiConfig) -> &mut String);

const FIELDS: [Field; 5] = [
    ("Accent", |c| &mut c.accent),
    ("Top bar", |c| &mut c.bg_topbar),
    ("Panel 1 (folders)", |c| &mut c.bg_panel1),
    ("Panel 2 (notes)", |c| &mut c.bg_panel2),
    ("Panel 3 (editor)", |c| &mut c.bg_panel3),
];

fn to_hex(c: &gdk::RGBA) -> String {
    let b = |v: f32| (v * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.red()), b(c.green()), b(c.blue()))
}

/// Open (or raise) the settings window. `on_list_change` rebuilds panel 2
/// after the compact toggle.
pub fn open(parent: &gtk::Window, state: &SharedState, on_list_change: Rc<dyn Fn()>) {
    if let Some(w) = OPEN.with(|o| o.borrow().clone()) {
        w.present();
        return;
    }
    let win = gtk::Window::builder()
        .title("Settings")
        .transient_for(parent)
        .default_width(380)
        .resizable(false)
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
        .label("Editor text size: Ctrl +  /  Ctrl −  /  Ctrl 0")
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

    win.set_child(Some(&grid));
    win.connect_close_request(|w| {
        OPEN.with(|o| o.borrow_mut().take());
        w.destroy();
        glib::Propagation::Stop
    });
    OPEN.with(|o| *o.borrow_mut() = Some(win.clone()));
    win.present();
}
