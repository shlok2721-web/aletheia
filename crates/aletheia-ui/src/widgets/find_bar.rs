//! [`FindBar`] — a self-contained find/replace bar: the query field, four
//! match-mode toggles (case-sensitive / whole word / regex / "any" — see
//! `crate::search::SearchOptions` for what each one means), prev/next
//! navigation, a match counter, and a collapsible replace row (replace
//! one / replace all).
//!
//! This is the *only* find/replace implementation in the app — both the
//! in-note find in the editor pane (`editor::mod`) and the stand-alone
//! Markdown file viewer (`mdfile`) embed one of these rather than
//! hand-rolling their own, so "add a feature to find/replace" only ever
//! means touching this file.
//!
//! A `FindBar` does not know what buffer it is searching; the owner calls
//! [`FindBar::set_target`] with the `(buffer, view, match tag, active-match
//! tag)` to search whenever the visible pane changes (e.g. flipping
//! between the raw-source and rendered-preview views), and [`FindBar::open`]
//! / [`FindBar::close`] to show or hide the bar. The bar hides itself
//! automatically once focus leaves it entirely (clicking anywhere in the
//! document, or tabbing away) — see the `EventControllerFocus` wired up in
//! [`FindBar::new`].

use crate::search::{self, SearchOptions};
use gtk::prelude::*;
use std::cell::{Cell, RefCell};
use std::rc::Rc;

type DeferredReplaceHandler = Rc<dyn Fn(String, SearchOptions, String)>;

#[derive(Clone)]
struct Target {
    buffer: gtk::TextBuffer,
    view: gtk::TextView,
    match_tag: gtk::TextTag,
    active_tag: gtk::TextTag,
    /// Whether this buffer may be edited by Replace/Replace All (the
    /// rendered-preview buffers in both the editor and the stand-alone
    /// viewer are search-only).
    editable: bool,
}

struct Inner {
    root: gtk::Box,
    find_entry: gtk::SearchEntry,
    /// `i` — ignore case. The default; the leader of the case radio group.
    icase_btn: gtk::ToggleButton,
    case_btn: gtk::ToggleButton,
    upper_btn: gtk::ToggleButton,
    lower_btn: gtk::ToggleButton,
    word_btn: gtk::ToggleButton,
    spaced_btn: gtk::ToggleButton,
    regex_btn: gtk::ToggleButton,
    any_btn: gtk::ToggleButton,
    prev_btn: gtk::Button,
    next_btn: gtk::Button,
    count_label: gtk::Label,
    replace_toggle: gtk::ToggleButton,
    close_btn: gtk::Button,
    replace_row: gtk::Box,
    replace_entry: gtk::Entry,
    replace_btn: gtk::Button,
    replace_all_btn: gtk::Button,

    target: RefCell<Option<Target>>,
    matches: RefCell<Vec<search::Match>>,
    active: Cell<usize>,
    /// Scroll hooks of the current target's view: matches are only ever
    /// tagged inside the visible area, and repainted as it moves.
    scroll_hooks: RefCell<Vec<(gtk::Adjustment, glib::SignalHandlerId)>>,
    /// Offset ranges currently carrying the match / active tags, so a
    /// repaint clears only those instead of sweeping the whole buffer.
    /// Big file that is still loading: Replace All is handed to the owner
    /// (it rewrites the file on disk) instead of editing the buffer.
    deferred: Cell<bool>,
    deferred_handler: RefCell<Option<DeferredReplaceHandler>>,
    painted: Cell<(i32, i32)>,
    painted_active: Cell<(i32, i32)>,
    /// Set while we are opening/closing or applying a replace, so the
    /// focus-out handler doesn't re-enter and fight with itself.
    guard: Cell<bool>,
}

/// A find/replace bar. Cheap to `.clone()` (an `Rc` underneath), the same
/// way `EditorPane` and the other panel types in this crate are.
#[derive(Clone)]
pub struct FindBar {
    inner: Rc<Inner>,
}

/// Register the pair of tags a [`FindBar`] needs on a buffer: a dim
/// highlight for every match, and a brighter one for the active match.
/// Called once per buffer when it is created (both the editor pane's
/// source/preview buffers and the stand-alone viewer's do this).
pub fn add_search_tags(buffer: &gtk::TextBuffer, name: &str) -> (gtk::TextTag, gtk::TextTag) {
    let table = buffer.tag_table();
    let matches = gtk::TextTag::builder()
        .name(format!("{name}-match"))
        .background("#4a4226")
        .build();
    let active = gtk::TextTag::builder()
        .name(format!("{name}-active"))
        .background("#80652a")
        .build();
    table.add(&matches);
    table.add(&active);
    (matches, active)
}

fn toggle(label: &str, tooltip: &str) -> gtk::ToggleButton {
    gtk::ToggleButton::builder()
        .label(label)
        .tooltip_text(tooltip)
        .css_classes(["al-find-toggle"])
        .build()
}

impl FindBar {
    /// Build the widget tree. Nothing is wired to a buffer yet — call
    /// [`set_target`](Self::set_target) before [`open`](Self::open).
    pub fn new() -> Self {
        let root = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root.add_css_class("al-find-bar");
        root.set_visible(false);

        let find_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        find_row.add_css_class("al-editor-search-row");

        let find_entry = gtk::SearchEntry::new();
        find_entry.set_hexpand(true);
        find_entry.set_placeholder_text(Some("Find…"));
        find_entry.add_css_class("al-search-entry");
        find_row.append(&find_entry);

        let icase_btn = toggle("i", "Ignore case (default)");
        let case_btn = toggle("Aa", "Exact case — match the query's upper/lower case");
        let upper_btn = toggle(
            "U",
            "UPPERCASE only — match only where the found text is ALL CAPS",
        );
        let lower_btn = toggle(
            "l",
            "lowercase only — match only where the found text is all lowercase",
        );
        // One case mode at a time: a GTK radio group, `i` is the default.
        for b in [&case_btn, &upper_btn, &lower_btn] {
            b.set_group(Some(&icase_btn));
        }
        icase_btn.set_active(true);
        let word_btn = toggle(
            "W",
            "Whole word — standalone match (`##` is not found inside `###`)",
        );
        let spaced_btn = toggle(
            "WW",
            "Spaced — whitespace (or line/text start/end) on both sides",
        );
        let regex_btn = toggle(".*", "Regular expression");
        let any_btn = toggle(
            "All",
            "All — ignore W / WW / regex and find the text anywhere, even inside other characters",
        );
        for b in [
            &icase_btn,
            &case_btn,
            &upper_btn,
            &lower_btn,
            &word_btn,
            &spaced_btn,
            &regex_btn,
            &any_btn,
        ] {
            find_row.append(b);
        }

        let count_label = gtk::Label::new(Some(""));
        count_label.add_css_class("al-editor-search-count");
        find_row.append(&count_label);

        let prev_btn = gtk::Button::builder()
            .label("↑")
            .tooltip_text("Previous match (Shift+Enter)")
            .build();
        find_row.append(&prev_btn);
        let next_btn = gtk::Button::builder()
            .label("↓")
            .tooltip_text("Next match (Enter)")
            .build();
        find_row.append(&next_btn);

        let replace_toggle = gtk::ToggleButton::builder()
            .label("⇄")
            .tooltip_text("Toggle replace (Ctrl+H)")
            .css_classes(["al-find-toggle"])
            .build();
        find_row.append(&replace_toggle);

        let close_btn = gtk::Button::builder()
            .label("✕")
            .tooltip_text("Close find (Esc)")
            .build();
        find_row.append(&close_btn);

        let replace_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
        replace_row.add_css_class("al-editor-search-row");
        replace_row.add_css_class("al-replace-row");
        replace_row.set_visible(false);

        let replace_entry = gtk::Entry::builder()
            .hexpand(true)
            .placeholder_text("Replace with…  (Enter: replace · Ctrl+Enter: all)")
            .css_classes(["al-search-entry"])
            .build();
        replace_row.append(&replace_entry);
        let replace_btn = gtk::Button::builder().label("Replace").build();
        replace_row.append(&replace_btn);
        let replace_all_btn = gtk::Button::builder().label("Replace All").build();
        replace_row.append(&replace_all_btn);

        root.append(&find_row);
        root.append(&replace_row);

        let this = Self {
            inner: Rc::new(Inner {
                root,
                find_entry,
                icase_btn,
                case_btn,
                upper_btn,
                lower_btn,
                word_btn,
                spaced_btn,
                regex_btn,
                any_btn,
                prev_btn,
                next_btn,
                count_label,
                replace_toggle,
                close_btn,
                replace_row,
                replace_entry,
                replace_btn,
                replace_all_btn,
                target: RefCell::new(None),
                matches: RefCell::new(Vec::new()),
                active: Cell::new(0),
                scroll_hooks: RefCell::new(Vec::new()),
                deferred: Cell::new(false),
                deferred_handler: RefCell::new(None),
                painted: Cell::new((0, 0)),
                painted_active: Cell::new((0, 0)),
                guard: Cell::new(false),
            }),
        };
        this.wire();
        this
    }

    /// The bar's root widget — append it wherever it should sit (directly
    /// under the header, or as an overlay child positioned at the top).
    pub fn widget(&self) -> &gtk::Box {
        &self.inner.root
    }

    /// Point the bar at a different buffer/view pair — call this whenever
    /// the visible pane changes (source vs. preview, or view vs. edit).
    /// `match_tag`/`active_tag` must already be registered on `buffer`'s
    /// tag table (see `editor::add_search_tags`, reused as-is).
    pub fn set_target(
        &self,
        buffer: &gtk::TextBuffer,
        view: &gtk::TextView,
        match_tag: &gtk::TextTag,
        active_tag: &gtk::TextTag,
        editable: bool,
    ) {
        // Leave the pane we are moving away from clean.
        self.clear_highlights();
        *self.inner.target.borrow_mut() = Some(Target {
            buffer: buffer.clone(),
            view: view.clone(),
            match_tag: match_tag.clone(),
            active_tag: active_tag.clone(),
            editable,
        });
        self.apply_editable(editable);
        self.hook_scrolling(view);
        if self.is_open() {
            self.refresh();
        }
    }

    /// Repaint the visible matches whenever the target view scrolls or
    /// re-lays-out. Weak reference: the hook lives on the view's adjustment.
    fn hook_scrolling(&self, view: &gtk::TextView) {
        for (adj, id) in self.inner.scroll_hooks.borrow_mut().drain(..) {
            adj.disconnect(id);
        }
        let Some(adj) = view.vadjustment() else {
            return;
        };
        let mut ids = Vec::new();
        for changed in [false, true] {
            let weak = Rc::downgrade(&self.inner);
            let cb = move |_: &gtk::Adjustment| {
                if let Some(inner) = weak.upgrade() {
                    FindBar { inner }.paint_visible();
                }
            };
            let id = if changed {
                adj.connect_changed(cb)
            } else {
                adj.connect_value_changed(cb)
            };
            ids.push((adj.clone(), id));
        }
        self.inner.scroll_hooks.borrow_mut().extend(ids);
    }

    /// Change only whether Replace / Replace All are allowed for the current
    /// target (e.g. a big file finished loading). The replace *field* itself
    /// is never disabled: a dead, unclickable text box is worse than a
    /// disabled button next to it.
    pub fn set_editable(&self, editable: bool) {
        if let Some(t) = self.inner.target.borrow_mut().as_mut() {
            t.editable = editable;
        }
        self.apply_editable(editable);
    }

    /// `handler(query, options, replacement)` performs a whole-file Replace All
    /// somewhere other than the buffer (see [`set_deferred_replace`]).
    pub fn connect_deferred_replace(&self, f: impl Fn(String, SearchOptions, String) + 'static) {
        *self.inner.deferred_handler.borrow_mut() = Some(Rc::new(f));
    }

    /// While `on`, Replace All stays enabled even though the buffer itself is
    /// read-only, and is routed to the handler. Call after `set_target`.
    pub fn set_deferred_replace(&self, on: bool) {
        self.inner.deferred.set(on);
        let editable = self
            .inner
            .target
            .borrow()
            .as_ref()
            .is_some_and(|t| t.editable);
        self.inner.replace_all_btn.set_sensitive(on || editable);
        if on {
            self.inner
                .replace_all_btn
                .set_tooltip_text(Some("Replace in the whole file on disk (Ctrl+Z undoes it)"));
        } else if editable {
            self.inner.replace_all_btn.set_tooltip_text(None);
        }
    }

    fn apply_editable(&self, editable: bool) {
        self.inner.replace_row.set_sensitive(true);
        self.inner.replace_entry.set_sensitive(true);
        self.inner.replace_entry.set_editable(true);
        self.inner.replace_btn.set_sensitive(editable);
        self.inner.replace_all_btn.set_sensitive(editable);
        let tip = if editable {
            None
        } else {
            Some("Read-only here (rendered view or still loading) - press Ctrl+E to edit")
        };
        self.inner.replace_btn.set_tooltip_text(tip);
        self.inner.replace_all_btn.set_tooltip_text(tip);
    }

    pub fn is_open(&self) -> bool {
        self.inner.root.is_visible()
    }

    /// Re-run the search against the current target's *current* text if
    /// the bar is open; a no-op otherwise. Call this whenever the target
    /// buffer's content changes from something other than a replace made
    /// through this bar itself — e.g. the person typing in the source
    /// view, or a different note/file being loaded into the same buffer
    /// — so matches and highlights never go stale while the bar is open.
    ///
    /// Edits made by this bar's own Replace / Replace All are ignored here
    /// (they refresh once, themselves, when finished) — otherwise every
    /// single replacement would re-scan the note and yank the active match
    /// back to the first one.
    pub fn refresh_if_open(&self) {
        if self.is_open() && !self.inner.guard.get() {
            self.refresh();
        }
    }

    /// Show only the match-mode buttons enabled in Settings → Search options.
    /// A hidden mode is switched off so it can't silently affect results.
    fn apply_toggle_visibility(&self) {
        let cfg = crate::config::UiConfig::load();
        let i = &self.inner;
        let on = |id: &str| cfg.search_toggle_on(id);
        let mut reset_case = false;
        for (id, btn) in [
            ("aa", &i.case_btn),
            ("u", &i.upper_btn),
            ("l", &i.lower_btn),
        ] {
            let show = on(id);
            if !show && btn.is_active() {
                reset_case = true;
            }
            btn.set_visible(show);
        }
        if reset_case {
            i.icase_btn.set_active(true);
        }
        i.icase_btn.set_visible(on("aa") || on("u") || on("l"));
        for (id, btn) in [
            ("w", &i.word_btn),
            ("ww", &i.spaced_btn),
            ("re", &i.regex_btn),
            ("all", &i.any_btn),
        ] {
            let show = on(id);
            if !show {
                btn.set_active(false);
            }
            btn.set_visible(show);
        }
    }

    /// Show the bar and focus the query field. `with_replace` also opens
    /// the replace row (used for the Ctrl+H shortcut / "⇄" button).
    pub fn open(&self, with_replace: bool) {
        self.inner.guard.set(true);
        self.apply_toggle_visibility();
        self.inner.root.set_visible(true);
        if with_replace {
            self.inner.replace_toggle.set_active(true);
        }
        if with_replace {
            self.inner.replace_row.set_visible(true);
        }
        self.inner.find_entry.grab_focus();
        self.inner.find_entry.select_region(0, -1);
        self.refresh();
        self.inner.guard.set(false);
    }

    /// Hide the bar and clear all highlighting (but keep the query text
    /// and toggle states, so re-opening resumes where it left off).
    pub fn close(&self) {
        if !self.is_open() {
            return;
        }
        self.inner.guard.set(true);
        self.clear_highlights();
        self.inner.matches.borrow_mut().clear();
        self.inner.root.set_visible(false);
        self.inner.guard.set(false);
    }

    fn options(&self) -> SearchOptions {
        SearchOptions {
            case_sensitive: self.inner.case_btn.is_active(),
            upper_only: self.inner.upper_btn.is_active(),
            lower_only: self.inner.lower_btn.is_active(),
            whole_word: self.inner.word_btn.is_active(),
            spaced: self.inner.spaced_btn.is_active(),
            regex: self.inner.regex_btn.is_active(),
            any: self.inner.any_btn.is_active(),
        }
    }

    fn clear_highlights(&self) {
        if let Some(t) = self.inner.target.borrow().as_ref() {
            let start = t.buffer.start_iter();
            let end = t.buffer.end_iter();
            t.buffer.remove_tag(&t.match_tag, &start, &end);
            t.buffer.remove_tag(&t.active_tag, &start, &end);
        }
        self.inner.painted.set((0, 0));
        self.inner.painted_active.set((0, 0));
    }

    fn refresh(&self) {
        self.clear_highlights();
        let query = self.inner.find_entry.text().to_string();
        let Some(target) = self.inner.target.borrow().clone() else {
            self.inner.matches.borrow_mut().clear();
            self.inner.count_label.set_label("");
            return;
        };
        // `slice`, not `text`: the rendered preview has child anchors
        // (tables, rules, images). `text` drops them, but `iter_at_offset`
        // counts each as one character, so matches after the first anchor
        // would be a few characters off. `slice` keeps a U+FFFC placeholder
        // per anchor so offsets line up with the buffer.
        let text = target.buffer.slice(
            &target.buffer.start_iter(),
            &target.buffer.end_iter(),
            false,
        );
        let found = search::find_matches(text.as_str(), &query, &self.options());
        drop(text);
        match found {
            Ok(matches) => {
                let empty = matches.is_empty();
                // Start at the first match at/after the caret (wrapping), so
                // the view doesn't jump to the top of the file for nothing.
                let cursor = target.buffer.cursor_position();
                let mut first = matches.partition_point(|m| m.0 < cursor);
                if first >= matches.len() {
                    first = 0;
                }
                self.inner.matches.replace(matches);
                self.inner.active.set(first);
                if empty {
                    self.inner.count_label.set_label(if query.is_empty() {
                        ""
                    } else {
                        "0 matches"
                    });
                } else {
                    self.focus_match(first);
                }
            }
            Err(_) => {
                self.inner.matches.borrow_mut().clear();
                self.inner.count_label.set_label("Invalid pattern");
            }
        }
    }

    /// Tag the matches that are inside the visible area, plus the active one,
    /// and nothing else. Called on every refresh / step / scroll, so tagging
    /// cost depends on the screen, never on the size of the file or the
    /// number of matches.
    fn paint_visible(&self) {
        let Some(t) = self.inner.target.borrow().clone() else {
            return;
        };
        // Clear only what the previous paint tagged.
        let (p0, p1) = self.inner.painted.replace((0, 0));
        if p1 > p0 {
            let (a, b) = (t.buffer.iter_at_offset(p0), t.buffer.iter_at_offset(p1));
            t.buffer.remove_tag(&t.match_tag, &a, &b);
        }
        let (q0, q1) = self.inner.painted_active.replace((0, 0));
        if q1 > q0 {
            let (a, b) = (t.buffer.iter_at_offset(q0), t.buffer.iter_at_offset(q1));
            t.buffer.remove_tag(&t.active_tag, &a, &b);
        }
        if !self.is_open() {
            return;
        }
        let matches = self.inner.matches.borrow();
        if matches.is_empty() {
            return;
        }
        let rect = t.view.visible_rect();
        if rect.height() > 1 {
            let top = t.view.iter_at_location(rect.x(), rect.y());
            let bottom = t.view.iter_at_location(rect.x(), rect.y() + rect.height());
            let lo = top.map(|i| i.offset()).unwrap_or(0);
            let hi = bottom.map(|i| i.offset()).unwrap_or(i32::MAX);
            // `matches` is sorted: binary-search the first one on screen.
            let first = matches.partition_point(|m| m.1 <= lo);
            let (mut lo_p, mut hi_p) = (i32::MAX, 0);
            for (s, e) in matches[first..].iter().take_while(|m| m.0 <= hi) {
                let (a, b) = (t.buffer.iter_at_offset(*s), t.buffer.iter_at_offset(*e));
                t.buffer.apply_tag(&t.match_tag, &a, &b);
                lo_p = lo_p.min(*s);
                hi_p = hi_p.max(*e);
            }
            if hi_p > lo_p {
                self.inner.painted.set((lo_p, hi_p));
            }
        }
        if let Some((s, e)) = matches.get(self.inner.active.get()) {
            let (a, b) = (t.buffer.iter_at_offset(*s), t.buffer.iter_at_offset(*e));
            t.buffer.apply_tag(&t.active_tag, &a, &b);
            self.inner.painted_active.set((*s, *e));
        }
    }

    fn focus_match(&self, index: usize) {
        let Some((s, e)) = self.inner.matches.borrow().get(index).copied() else {
            return;
        };
        let Some(target) = self.inner.target.borrow().clone() else {
            return;
        };
        let _ = e;
        let mut start = target.buffer.iter_at_offset(s);
        // Only move the view when the match is not already on screen.
        let loc = target.view.iter_location(&start);
        let vis = target.view.visible_rect();
        if vis.height() <= 1 || loc.y() < vis.y() || loc.y() + loc.height() > vis.y() + vis.height()
        {
            target.view.scroll_to_iter(&mut start, 0.1, true, 0.5, 0.3);
        }
        self.paint_visible();
        let total = self.inner.matches.borrow().len();
        let plus = if total >= search::MAX_MATCHES {
            "+"
        } else {
            ""
        };
        self.inner
            .count_label
            .set_label(&format!("{} of {total}{plus}", index + 1));
    }

    fn navigate(&self, delta: isize) {
        let total = self.inner.matches.borrow().len();
        if total == 0 {
            return;
        }
        let current = self.inner.active.get() as isize;
        let next = (current + delta).rem_euclid(total as isize) as usize;
        self.inner.active.set(next);
        self.focus_match(next);
    }

    fn replace_current(&self) {
        let Some(target) = self.inner.target.borrow().clone() else {
            return;
        };
        if !target.editable {
            return;
        }
        let idx = self.inner.active.get();
        let Some((s, e)) = self.inner.matches.borrow().get(idx).copied() else {
            return;
        };
        let replacement = self.inner.replace_entry.text().to_string();
        self.inner.guard.set(true);
        target.buffer.begin_user_action();
        let mut start = target.buffer.iter_at_offset(s);
        let mut end = target.buffer.iter_at_offset(e);
        target.buffer.delete(&mut start, &mut end);
        target.buffer.insert(&mut start, &replacement);
        target.buffer.end_user_action();
        self.inner.guard.set(false);
        self.refresh();
        // Land on whichever match now sits at/after the replaced text,
        // so repeatedly pressing Replace walks forward through the note.
        let next_idx = self
            .inner
            .matches
            .borrow()
            .iter()
            .position(|(ms, _)| *ms >= s)
            .unwrap_or(0);
        if !self.inner.matches.borrow().is_empty() {
            self.inner.active.set(next_idx);
            self.focus_match(next_idx);
        }
    }

    /// One pass, one edit: the new text for the span from the first to the
    /// last match is built in memory and swapped in with a single
    /// delete + insert (one undo step, one syntax re-highlight), instead of
    /// one buffer edit per match.
    fn replace_all(&self) {
        let Some(target) = self.inner.target.borrow().clone() else {
            return;
        };
        if !target.editable {
            let handler = self.inner.deferred_handler.borrow().clone();
            let query = self.inner.find_entry.text().to_string();
            if let (true, Some(h), false) = (self.inner.deferred.get(), handler, query.is_empty()) {
                self.inner.count_label.set_label("Replacing on disk…");
                h(
                    query,
                    self.options(),
                    self.inner.replace_entry.text().to_string(),
                );
            }
            return;
        }
        let matches = self.inner.matches.borrow().clone();
        let (Some(&(first, _)), Some(&(_, last))) = (matches.first(), matches.last()) else {
            return;
        };
        let replacement = self.inner.replace_entry.text().to_string();
        let mut start = target.buffer.iter_at_offset(first);
        let mut end = target.buffer.iter_at_offset(last);
        let region = target.buffer.slice(&start, &end, false);
        let region = region.as_str();

        let mut out = String::with_capacity(region.len());
        let (mut byte, mut chr) = (0usize, first);
        let advance = |from: usize, n: i32| -> usize {
            from + region[from..]
                .chars()
                .take(n.max(0) as usize)
                .map(char::len_utf8)
                .sum::<usize>()
        };
        for (s, e) in &matches {
            let seg_start = byte;
            byte = advance(byte, *s - chr);
            out.push_str(&region[seg_start..byte]);
            byte = advance(byte, *e - *s);
            chr = *e;
            out.push_str(&replacement);
        }

        self.inner.guard.set(true);
        target.buffer.begin_user_action();
        target.buffer.delete(&mut start, &mut end);
        target.buffer.insert(&mut start, &out);
        target.buffer.end_user_action();
        self.inner.guard.set(false);
        self.refresh();
        if self.inner.matches.borrow().is_empty() {
            self.inner
                .count_label
                .set_label(&format!("Replaced {}", matches.len()));
        }
    }

    fn wire(&self) {
        let this = self.clone();
        self.inner
            .find_entry
            .connect_search_changed(move |_| this.refresh());

        // W and WW exclude each other.
        for (a, b) in [
            (&self.inner.word_btn, &self.inner.spaced_btn),
            (&self.inner.spaced_btn, &self.inner.word_btn),
        ] {
            let other = b.clone();
            a.connect_toggled(move |btn| {
                if btn.is_active() && other.is_active() {
                    other.set_active(false);
                }
            });
        }

        for toggle in [
            &self.inner.case_btn,
            &self.inner.upper_btn,
            &self.inner.lower_btn,
            &self.inner.word_btn,
            &self.inner.spaced_btn,
            &self.inner.regex_btn,
            &self.inner.any_btn,
        ] {
            let this = self.clone();
            toggle.connect_toggled(move |_| this.refresh());
        }

        {
            let this = self.clone();
            self.inner
                .prev_btn
                .connect_clicked(move |_| this.navigate(-1));
        }
        {
            let this = self.clone();
            self.inner
                .next_btn
                .connect_clicked(move |_| this.navigate(1));
        }
        {
            let this = self.clone();
            self.inner.close_btn.connect_clicked(move |_| this.close());
        }
        {
            let this = self.clone();
            self.inner
                .replace_toggle
                .connect_toggled(move |btn| this.inner.replace_row.set_visible(btn.is_active()));
        }
        {
            let this = self.clone();
            self.inner
                .replace_btn
                .connect_clicked(move |_| this.replace_current());
        }
        {
            let this = self.clone();
            self.inner
                .replace_all_btn
                .connect_clicked(move |_| this.replace_all());
        }

        // Enter / Shift+Enter navigate; Escape closes; Ctrl+H toggles
        // replace — from either the find or the replace field.
        for (entry, in_replace) in [
            (self.inner.find_entry.clone().upcast::<gtk::Widget>(), false),
            (
                self.inner.replace_entry.clone().upcast::<gtk::Widget>(),
                true,
            ),
        ] {
            let keys = gtk::EventControllerKey::new();
            keys.set_propagation_phase(gtk::PropagationPhase::Capture);
            let this = self.clone();
            keys.connect_key_pressed(move |_, keyval, _, mods| {
                let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
                let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
                match keyval {
                    // In the replace field Enter replaces the current match
                    // (Ctrl+Enter: all of them); in the find field it steps
                    // through the matches.
                    gdk::Key::Return | gdk::Key::KP_Enter if in_replace => {
                        if ctrl {
                            this.replace_all();
                        } else {
                            this.replace_current();
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        this.navigate(if shift { -1 } else { 1 });
                        glib::Propagation::Stop
                    }
                    gdk::Key::Escape => {
                        this.close();
                        glib::Propagation::Stop
                    }
                    gdk::Key::h | gdk::Key::H if ctrl => {
                        let on = !this.inner.replace_toggle.is_active();
                        this.inner.replace_toggle.set_active(on);
                        if on {
                            this.inner.replace_entry.grab_focus();
                        }
                        glib::Propagation::Stop
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
            entry.add_controller(keys);
        }

        // Auto-hide: once focus has left the whole bar (query field,
        // toggles, buttons, replace field — all of them), close it. This
        // is what makes "click anywhere in the document" dismiss the bar
        // without needing an explicit outside-click handler on the rest
        // of the window.
        let focus = gtk::EventControllerFocus::new();
        let this = self.clone();
        focus.connect_leave(move |_| {
            if !this.inner.guard.get() {
                this.close();
            }
        });
        self.inner.root.add_controller(focus);
    }
}

impl Default for FindBar {
    fn default() -> Self {
        Self::new()
    }
}
