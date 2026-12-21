//! Settings window with two pages (sidebar on the left):
//! - **General** — typography & layout (heading / text alignment, reading
//!   width, interface size, compact list) and colours (accent + per-panel
//!   backgrounds, hex). Every change applies live and is saved to `ui.conf`
//!   immediately (the file is a few hundred bytes).
//! - **Keyboard shortcuts** — the searchable list from [`crate::shortcuts`].
//!
//! The page is built from "cards": rounded groups of rows, each row being a
//! title (+ optional hint) on the left and its control on the right.

use crate::config::{
    valid_hex, TextAlign, SEARCH_TOGGLES, UiConfig, CONTENT_WIDTHS, MAX_TOPBAR_HEIGHT, MAX_UI_SCALE,
    MIN_TOPBAR_HEIGHT, MIN_UI_SCALE,
};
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
    ("Folders panel", |c| &mut c.bg_panel1),
    ("Notes panel", |c| &mut c.bg_panel2),
    ("Editor", |c| &mut c.bg_panel3),
    ("Accent · folders", |c| &mut c.accent_panel1),
    ("Accent · notes", |c| &mut c.accent_panel2),
    ("Accent · editor", |c| &mut c.accent_panel3),
];

/// Index of the first per-panel accent row in [`FIELDS`].
const PANEL_ACCENT_ROW: usize = 5;

/// Rows 1..=4 of [`FIELDS`] are surfaces; the rest are accents.
fn is_surface(row: usize) -> bool {
    (1..PANEL_ACCENT_ROW).contains(&row)
}

fn to_hex(c: &gdk::RGBA) -> String {
    let b = |v: f32| (v * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.red()), b(c.green()), b(c.blue()))
}

// --- small building blocks ---------------------------------------------------

fn card() -> gtk::Box {
    let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
    card.add_css_class("al-card");
    card
}

/// The last row of a card has no divider underneath.
fn finish_card(card: &gtk::Box) {
    if let Some(last) = card.last_child() {
        last.add_css_class("last");
    }
}

fn group_title(text: &str) -> gtk::Label {
    gtk::Label::builder()
        .label(text.to_uppercase())
        .halign(gtk::Align::Start)
        .css_classes(["al-settings-group-title"])
        .build()
}

/// One card row: title (+ hint) on the left; the caller appends the control.
fn row(title: &str, hint: Option<&str>) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 16);
    row.add_css_class("al-card-row");
    let text = gtk::Box::new(gtk::Orientation::Vertical, 2);
    text.set_hexpand(true);
    text.set_valign(gtk::Align::Center);
    text.append(
        &gtk::Label::builder()
            .label(title)
            .halign(gtk::Align::Start)
            .xalign(0.0)
            .css_classes(["al-card-row-title"])
            .build(),
    );
    if let Some(hint) = hint {
        text.append(
            &gtk::Label::builder()
                .label(hint)
                .halign(gtk::Align::Start)
                .xalign(0.0)
                .wrap(true)
                .css_classes(["al-card-row-hint"])
                .build(),
        );
    }
    row.append(&text);
    row
}

/// Pill-shaped single-choice control (a radio group drawn as one segment
/// strip). `on_pick` runs only on user changes, never while it is built.
fn segmented<T: Copy + PartialEq + 'static>(
    options: &[(T, &str)],
    current: T,
    on_pick: impl Fn(T) + 'static,
) -> gtk::Box {
    let strip = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    strip.add_css_class("al-segmented");
    strip.set_valign(gtk::Align::Center);
    let on_pick = Rc::new(on_pick);
    let mut first: Option<gtk::ToggleButton> = None;
    for (value, label) in options {
        let button = gtk::ToggleButton::with_label(label);
        button.set_focus_on_click(false);
        match &first {
            Some(f) => button.set_group(Some(f)),
            None => first = Some(button.clone()),
        }
        button.set_active(*value == current);
        let (value, on_pick) = (*value, on_pick.clone());
        button.connect_toggled(move |b| {
            if b.is_active() {
                on_pick(value);
            }
        });
        strip.append(&button);
    }
    strip
}

fn page_header(title: &str, sub: &str) -> gtk::Box {
    let head = gtk::Box::new(gtk::Orientation::Vertical, 4);
    head.append(
        &gtk::Label::builder()
            .label(title)
            .halign(gtk::Align::Start)
            .css_classes(["al-settings-heading"])
            .build(),
    );
    head.append(
        &gtk::Label::builder()
            .label(sub)
            .halign(gtk::Align::Start)
            .xalign(0.0)
            .wrap(true)
            .css_classes(["al-settings-sub"])
            .build(),
    );
    head
}

/// Open (or raise) the settings window. `on_list_change` rebuilds panel 2
/// after the compact toggle; `on_appearance_change` re-applies alignment and
/// reading width to the open editor.
pub fn open(
    parent: &gtk::Window,
    state: &SharedState,
    on_list_change: Rc<dyn Fn()>,
    on_appearance_change: Rc<dyn Fn()>,
) {
    open_page(
        parent,
        state,
        on_list_change,
        on_appearance_change,
        Page::General,
    );
}

/// Like [`open`], but shows `page` (also when the window is already open).
pub fn open_page(
    parent: &gtk::Window,
    state: &SharedState,
    on_list_change: Rc<dyn Fn()>,
    on_appearance_change: Rc<dyn Fn()>,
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
        .default_width(800)
        .default_height(660)
        .resizable(true)
        .css_classes(["al-settings"])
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

    let content = gtk::Box::new(gtk::Orientation::Vertical, 0);
    content.set_margin_top(28);
    content.set_margin_bottom(28);
    content.set_margin_start(32);
    content.set_margin_end(32);
    content.append(&page_header(
        "General",
        "Typography, layout and colours. Changes apply instantly.",
    ));

    // --- typography & layout ------------------------------------------------
    content.append(&group_title("Typography & layout"));
    let layout = card();

    {
        let r = row(
            "Heading alignment",
            Some("Headings in the reading view, and the note title."),
        );
        let (apply, changed) = (apply.clone(), on_appearance_change.clone());
        r.append(&segmented(
            &[
                (TextAlign::Left, TextAlign::Left.label()),
                (TextAlign::Center, TextAlign::Center.label()),
                (TextAlign::Right, TextAlign::Right.label()),
            ],
            match state.ui.borrow().heading_align {
                TextAlign::Justify => TextAlign::Left,
                a => a,
            },
            move |v| {
                apply(&|c| c.heading_align = v);
                changed();
            },
        ));
        layout.append(&r);
    }
    {
        let r = row(
            "Text alignment",
            Some("Paragraphs in the reading view. Lists, quotes and code stay left-aligned unless you pick Justify."),
        );
        let (apply, changed) = (apply.clone(), on_appearance_change.clone());
        let opts: Vec<(TextAlign, &str)> = TextAlign::ALL.iter().map(|a| (*a, a.label())).collect();
        r.append(&segmented(&opts, state.ui.borrow().text_align, move |v| {
            apply(&|c| c.text_align = v);
            changed();
        }));
        layout.append(&r);
    }
    {
        let r = row(
            "Reading width",
            Some("Maximum width of the text column in the editor."),
        );
        let (apply, changed) = (apply.clone(), on_appearance_change.clone());
        // Snap a hand-edited width to the nearest preset for display.
        let current = {
            let w = state.ui.borrow().content_width;
            if w <= 0 {
                0
            } else {
                CONTENT_WIDTHS
                    .iter()
                    .filter(|(px, _)| *px > 0)
                    .min_by_key(|(px, _)| (*px - w).abs())
                    .map(|(px, _)| *px)
                    .unwrap_or(0)
            }
        };
        r.append(&segmented(&CONTENT_WIDTHS, current, move |v| {
            apply(&|c| c.content_width = v);
            changed();
        }));
        layout.append(&r);
    }

    let scale = gtk::Scale::with_range(
        gtk::Orientation::Horizontal,
        MIN_UI_SCALE,
        MAX_UI_SCALE,
        0.05,
    );
    {
        let r = row("Interface size", Some("Top bar, folders and notes panels."));
        scale.set_value(state.ui.borrow().ui_scale);
        scale.set_width_request(190);
        scale.set_draw_value(true);
        scale.set_value_pos(gtk::PositionType::Right);
        scale.set_valign(gtk::Align::Center);
        let apply = apply.clone();
        scale.connect_value_changed(move |s| {
            let v = (s.value() * 20.0).round() / 20.0;
            apply(&|c| c.ui_scale = v);
        });
        r.append(&scale);
        layout.append(&r);
    }
    {
        let r = row(
            "Top bar height",
            Some("Also: drag the bottom edge of the top bar."),
        );
        let bar = gtk::Scale::with_range(
            gtk::Orientation::Horizontal,
            MIN_TOPBAR_HEIGHT as f64,
            MAX_TOPBAR_HEIGHT as f64,
            1.0,
        );
        bar.set_value(state.ui.borrow().topbar_height as f64);
        bar.set_width_request(190);
        bar.set_draw_value(true);
        bar.set_digits(0);
        bar.set_value_pos(gtk::PositionType::Right);
        bar.set_valign(gtk::Align::Center);
        let apply = apply.clone();
        bar.connect_value_changed(move |s| {
            let v = s.value().round() as i32;
            apply(&|c| c.topbar_height = v);
        });
        r.append(&bar);
        layout.append(&r);
    }
    {
        let r = row(
            "Compact note list",
            Some("One line per note: title and time."),
        );
        let sw = gtk::Switch::builder()
            .active(state.ui.borrow().notelist_compact)
            .valign(gtk::Align::Center)
            .build();
        let apply = apply.clone();
        sw.connect_active_notify(move |s| {
            let on = s.is_active();
            apply(&|c| c.notelist_compact = on);
            on_list_change();
        });
        r.append(&sw);
        layout.append(&r);
    }
    finish_card(&layout);
    content.append(&layout);

    // --- search ---------------------------------------------------------------
    content.append(&group_title("Search options"));
    let search = card();
    for (id, label, title, hint) in SEARCH_TOGGLES {
        let r = row(&format!("{title}  ·  button “{label}”"), Some(hint));
        let sw = gtk::Switch::builder()
            .active(state.ui.borrow().search_toggle_on(id))
            .valign(gtk::Align::Center)
            .build();
        let apply = apply.clone();
        sw.connect_active_notify(move |s| {
            let on = s.is_active();
            apply(&|c| c.set_search_toggle(id, on));
        });
        r.append(&sw);
        search.append(&r);
    }
    finish_card(&search);
    content.append(&search);
    content.append(&gtk::Label::builder()
        .label("Shown in the find bar (Ctrl+F). Plain case-insensitive search (i) is always the default when no case button is on.")
        .halign(gtk::Align::Start)
        .xalign(0.0)
        .wrap(true)
        .css_classes(["al-settings-sub"])
        .build());

    // --- colours --------------------------------------------------------------
    let surfaces = card();
    let accents = card();
    for (index, (label, field)) in FIELDS.iter().enumerate() {
        let r = row(label, None);
        let current = field(&mut state.ui.borrow_mut()).clone();
        let entry = gtk::Entry::builder()
            .text(&current)
            .max_length(7)
            .width_chars(8)
            .valign(gtk::Align::Center)
            .css_classes(["al-hex"])
            .build();
        let button = gtk::ColorDialogButton::new(Some(gtk::ColorDialog::new()));
        button.set_valign(gtk::Align::Center);
        button.set_rgba(&gdk::RGBA::parse(&current).unwrap_or(gdk::RGBA::BLACK));
        let controls = gtk::Box::new(gtk::Orientation::Horizontal, 8);
        controls.append(&entry);
        controls.append(&button);
        r.append(&controls);
        if is_surface(index) {
            surfaces.append(&r);
        } else {
            accents.append(&r);
        }

        let is_main_accent = index == 0;
        let pairs2 = pairs.clone();
        let (field, apply2, button2) = (*field, apply.clone(), button.clone());
        entry.connect_changed(move |e| {
            let t = e.text().to_ascii_lowercase();
            let cls: &[&str] = if valid_hex(&t) {
                &["al-hex"]
            } else {
                &["al-hex", "error"]
            };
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
    finish_card(&surfaces);
    finish_card(&accents);
    content.append(&group_title("Surfaces"));
    content.append(&surfaces);
    content.append(&group_title("Accent"));
    content.append(&accents);

    // --- footer ---------------------------------------------------------------
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    footer.set_margin_top(22);
    let hint = gtk::Label::builder()
        .label("Editor text size: Ctrl +  /  Ctrl −  /  Ctrl 0   ·   All shortcuts: Ctrl /")
        .css_classes(["al-settings-sub"])
        .halign(gtk::Align::Start)
        .hexpand(true)
        .xalign(0.0)
        .wrap(true)
        .build();
    footer.append(&hint);
    let reset = gtk::Button::with_label("Reset colors & size");
    reset.add_css_class("al-plain");
    reset.set_valign(gtk::Align::Center);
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
            apply(&|c| {
                c.ui_scale = 1.0;
                c.topbar_height = crate::config::DEFAULT_TOPBAR_HEIGHT;
            });
        });
    }
    footer.append(&reset);
    content.append(&footer);

    // --- pages ----------------------------------------------------------------
    let general = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Never)
        .child(&content)
        .build();
    let stack = gtk::Stack::builder().hexpand(true).vexpand(true).build();
    stack.add_css_class("al-settings-page");
    stack.add_titled(&general, Some(Page::General.name()), "General");
    stack.add_titled(
        &crate::shortcuts::build_page(),
        Some(Page::Shortcuts.name()),
        "Keyboard shortcuts",
    );
    stack.set_visible_child_name(page.name());

    let sidebar = gtk::StackSidebar::builder().stack(&stack).build();
    sidebar.set_width_request(200);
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
