//! Editor side of [`super::lint`]: re-checks a Python / shell document a
//! moment after it changes and underlines what it finds.

use super::doc::Doc;
use super::lint::{self, Issue};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

/// Wait for a pause in typing before checking.
const DELAY: Duration = Duration::from_millis(600);
/// Bigger files are not checked, so typing in them stays smooth.
const MAX_CHARS: i32 = 1_000_000;
const MAX_UNDERLINES: usize = 500;

pub struct Checker {
    doc: std::rc::Weak<Doc>,
    error_tag: gtk::TextTag,
    warning_tag: gtk::TextTag,
    /// `None`: not a script (or too big), so there is nothing to show.
    issues: RefCell<Option<Vec<Issue>>>,
    /// Bumped on every edit; a timer only runs if nothing changed since.
    generation: Cell<u64>,
    on_update: Box<dyn Fn()>,
}

fn underline(buffer: &gtk::TextBuffer, name: &str, colour: gdk::RGBA) -> gtk::TextTag {
    let tag = gtk::TextTag::builder()
        .name(name)
        .underline(pango::Underline::Error)
        .underline_rgba(&colour)
        .build();
    buffer.tag_table().add(&tag);
    tag
}

impl Checker {
    pub fn attach(doc: &Rc<Doc>, on_update: impl Fn() + 'static) -> Rc<Self> {
        let buffer = doc.buffer.upcast_ref::<gtk::TextBuffer>();
        let red = gdk::RGBA::new(0.95, 0.35, 0.35, 1.0);
        let amber = gdk::RGBA::new(0.90, 0.72, 0.30, 1.0);
        let this = Rc::new(Self {
            doc: Rc::downgrade(doc),
            error_tag: underline(buffer, "al-te-lint-error", red),
            warning_tag: underline(buffer, "al-te-lint-warning", amber),
            issues: RefCell::new(None),
            generation: Cell::new(0),
            on_update: Box::new(on_update),
        });
        let weak = Rc::downgrade(&this);
        buffer.connect_changed(move |_| {
            if let Some(this) = weak.upgrade() {
                this.schedule();
            }
        });
        this.schedule();
        this
    }

    fn schedule(self: &Rc<Self>) {
        let generation = self.generation.get() + 1;
        self.generation.set(generation);
        let weak = Rc::downgrade(self);
        glib::timeout_add_local_once(DELAY, move || {
            if let Some(this) = weak.upgrade() {
                if this.generation.get() == generation {
                    this.run();
                }
            }
        });
    }

    fn run(self: &Rc<Self>) {
        let Some(doc) = self.doc.upgrade() else {
            return;
        };
        // Half a file would report everything as unclosed.
        if doc.is_loading() {
            self.schedule();
            return;
        }
        let buffer = doc.buffer.upcast_ref::<gtk::TextBuffer>();
        let (start, end) = buffer.bounds();
        buffer.remove_tag(&self.error_tag, &start, &end);
        buffer.remove_tag(&self.warning_tag, &start, &end);

        let issues = (buffer.char_count() <= MAX_CHARS)
            .then(|| buffer.text(&start, &end, true))
            .and_then(|text| {
                let first = text.lines().next().unwrap_or("");
                let lang = lint::detect(&doc.path, first)?;
                Some(lint::check(lang, &text))
            });
        for issue in issues.iter().flatten().take(MAX_UNDERLINES) {
            let Some((from, to)) = span(buffer, issue) else {
                continue;
            };
            let tag = if issue.error {
                &self.error_tag
            } else {
                &self.warning_tag
            };
            buffer.apply_tag(tag, &from, &to);
        }
        *self.issues.borrow_mut() = issues;
        (self.on_update)();
    }

    /// Status-bar text and tooltip, or `None` for files that aren't checked.
    pub fn summary(&self) -> Option<(String, String)> {
        let issues = self.issues.borrow();
        let issues = issues.as_ref()?;
        if issues.is_empty() {
            return Some(("✓ Syntax".into(), "No basic syntax problems found".into()));
        }
        let errors = issues.iter().filter(|i| i.error).count();
        let warnings = issues.len() - errors;
        let plural = |n: usize| if n == 1 { "" } else { "s" };
        let mut parts = Vec::new();
        if errors > 0 {
            parts.push(format!("✗ {errors} error{}", plural(errors)));
        }
        if warnings > 0 {
            parts.push(format!("⚠ {warnings} warning{}", plural(warnings)));
        }
        let mut tip: Vec<String> = issues
            .iter()
            .take(12)
            .map(|i| format!("Line {}: {}", i.line + 1, i.message))
            .collect();
        if issues.len() > tip.len() {
            tip.push(format!("… and {} more", issues.len() - tip.len()));
        }
        tip.push("Click to go to the next one".into());
        Some((parts.join("  "), tip.join("\n")))
    }

    /// Move the caret to the next problem after it (wrapping round).
    pub fn goto_next(&self) {
        let Some(doc) = self.doc.upgrade() else {
            return;
        };
        let buffer = doc.buffer.upcast_ref::<gtk::TextBuffer>();
        let caret = buffer.iter_at_mark(&buffer.get_insert());
        let here = (caret.line() as usize, caret.line_offset() as usize);
        let target = {
            let issues = self.issues.borrow();
            let Some(issues) = issues.as_ref() else {
                return;
            };
            let next = issues.iter().find(|i| (i.line, i.col) > here);
            next.or_else(|| issues.first())
                .and_then(|i| position(buffer, i))
        };
        if let Some(target) = target {
            buffer.place_cursor(&target);
            doc.view
                .scroll_to_mark(&buffer.get_insert(), 0.1, true, 0.0, 0.3);
            doc.view.grab_focus();
        }
    }
}

/// Where `issue` starts, if that line still exists.
fn position(buffer: &gtk::TextBuffer, issue: &Issue) -> Option<gtk::TextIter> {
    let mut at = buffer.iter_at_line(issue.line as i32)?;
    for _ in 0..issue.col {
        if at.ends_line() {
            break;
        }
        at.forward_char();
    }
    Some(at)
}

/// The characters to underline: to the end of the line for trailing space,
/// otherwise one (the previous one if the position is past the line's end).
fn span(buffer: &gtk::TextBuffer, issue: &Issue) -> Option<(gtk::TextIter, gtk::TextIter)> {
    let mut from = position(buffer, issue)?;
    let mut to = from;
    if from.ends_line() {
        if !from.starts_line() {
            from.backward_char();
        }
    } else if issue.message == "Trailing space" {
        to.forward_to_line_end();
    } else {
        to.forward_char();
    }
    Some((from, to))
}
