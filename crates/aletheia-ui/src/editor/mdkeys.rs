//! Markdown formatting keys shared by every editor in the app: the notes
//! editor (`editor::EditorPane`) and the stand-alone text editor
//! (`texteditor`, for external `.md` files). One implementation, two users:
//! the functions only need a `TextBuffer` + its `TextView`, so they work on
//! the plain GTK buffer of the notes editor and on the GtkSourceView buffer
//! of the text editor alike.

use super::format::{heading_level, parse_list_prefix};
use gtk::prelude::*;

/// Handle a formatting shortcut. Returns `true` when the key was consumed.
/// Does nothing on a read-only view.
///
/// * `Ctrl+B` bold · `Ctrl+I` italic · `Ctrl+U` underline · `Ctrl+K` link ·
///   `` Ctrl+` `` code · `Ctrl+]` / `Ctrl+[` indent / outdent
/// * `Ctrl+Shift+X` strikethrough · `+M` highlight · `+H` cycle heading ·
///   `+L` bullets · `+O` numbered · `+T` tasks · `+Q` quote · `+D` rule
/// * `Ctrl+Alt+G` turn space-aligned text (selection, or the block around the
///   caret) into a pipe table
/// * `Ctrl+Alt+S` superscript · `+L` subscript · `+C` code block · `+T` table
/// * `Enter` inside a list continues it
///
/// Image picking (`Ctrl+Shift+I`) and undo/redo stay with the caller.
pub fn handle_key(
    buf: &gtk::TextBuffer,
    view: &gtk::TextView,
    keyval: gdk::Key,
    mods: gdk::ModifierType,
) -> bool {
    use gdk::Key;
    if !view.is_editable() {
        return false;
    }
    let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
    let alt = mods.contains(gdk::ModifierType::ALT_MASK);
    let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
    let is = |a: Key, b: Key| keyval == a || keyval == b;

    if ctrl && !alt && !shift {
        if is(Key::b, Key::B) {
            wrap_selection(buf, view, "**", "**");
        } else if is(Key::i, Key::I) {
            wrap_selection(buf, view, "*", "*");
        } else if is(Key::u, Key::U) {
            wrap_selection(buf, view, "<u>", "</u>");
        } else if is(Key::k, Key::K) {
            wrap_selection(buf, view, "[", "](url)");
        } else if keyval == Key::grave {
            wrap_selection(buf, view, "`", "`");
        } else if keyval == Key::bracketright {
            shift_line(buf, view, true);
        } else if keyval == Key::bracketleft {
            shift_line(buf, view, false);
        } else {
            return false;
        }
        return true;
    }
    if ctrl && !alt && shift {
        if is(Key::x, Key::X) {
            wrap_selection(buf, view, "~~", "~~");
        } else if is(Key::m, Key::M) {
            wrap_selection(buf, view, "==", "==");
        } else if is(Key::h, Key::H) {
            cycle_heading(buf, view);
        } else if is(Key::l, Key::L) {
            toggle_line_prefix(buf, view, "- ");
        } else if is(Key::o, Key::O) {
            toggle_line_prefix(buf, view, "1. ");
        } else if is(Key::t, Key::T) {
            toggle_line_prefix(buf, view, "- [ ] ");
        } else if is(Key::q, Key::Q) {
            toggle_line_prefix(buf, view, "> ");
        } else if is(Key::d, Key::D) {
            insert_block(buf, view, "\n\n---\n\n", 0);
        } else {
            return false;
        }
        return true;
    }
    if ctrl && alt && !shift {
        if is(Key::s, Key::S) {
            wrap_selection(buf, view, "^", "^");
        } else if is(Key::l, Key::L) {
            wrap_selection(buf, view, "~", "~");
        } else if is(Key::c, Key::C) {
            insert_block(buf, view, "\n```\n\n```\n", 5);
        } else if is(Key::g, Key::G) {
            return convert_to_table(buf, view);
        } else if is(Key::t, Key::T) {
            insert_block(
                buf,
                view,
                "\n| Column A | Column B |\n| --- | --- |\n| | |\n",
                0,
            );
        } else {
            return false;
        }
        return true;
    }
    // Plain Enter inside a list item continues the list.
    if !ctrl && !alt && !shift && is(Key::Return, Key::KP_Enter) {
        return continue_list(buf, view);
    }
    false
}

pub fn continue_list(buf: &gtk::TextBuffer, view: &gtk::TextView) -> bool {
    if buf.selection_bounds().is_some() {
        return false;
    }
    let cursor = buf.iter_at_mark(&buf.get_insert());
    let mut line_start = cursor;
    line_start.set_line_offset(0);
    let before = buf.text(&line_start, &cursor, false).to_string();
    let Some(prefix) = parse_list_prefix(&before) else {
        return false;
    };

    let mut line_end = cursor;
    if !line_end.ends_line() {
        line_end.forward_to_line_end();
    }
    let after = buf.text(&cursor, &line_end, false).to_string();

    if prefix.content.trim().is_empty() && after.trim().is_empty() {
        // Empty item: end the list by clearing the marker.
        let mut start = line_start;
        let mut end = line_end;
        buf.delete(&mut start, &mut end);
        return true;
    }

    let insert = format!("\n{}{}", prefix.indent, prefix.next_marker());
    buf.insert_at_cursor(&insert);
    view.scroll_mark_onscreen(&buf.get_insert());
    true
}

pub fn wrap_selection(buf: &gtk::TextBuffer, view: &gtk::TextView, prefix: &str, suffix: &str) {
    if let Some((mut start, mut end)) = buf.selection_bounds() {
        let selected = buf.text(&start, &end, false).to_string();
        let already = selected.chars().count() >= prefix.chars().count() + suffix.chars().count()
            && selected.starts_with(prefix)
            && selected.ends_with(suffix)
            // `*x*` inside `**x**` must not be mistaken for italic.
            && !(prefix == "*" && selected.starts_with("**"));
        let replacement = if already {
            selected[prefix.len()..selected.len() - suffix.len()].to_string()
        } else {
            format!("{prefix}{selected}{suffix}")
        };
        buf.begin_user_action();
        buf.delete(&mut start, &mut end);
        buf.insert(&mut start, &replacement);
        buf.end_user_action();
    } else {
        let mut iter = buf.iter_at_mark(&buf.get_insert());
        buf.insert(&mut iter, &format!("{prefix}{suffix}"));
        let mut caret = buf.iter_at_mark(&buf.get_insert());
        caret.backward_chars(suffix.chars().count() as i32);
        buf.place_cursor(&caret);
    }
    view.grab_focus();
}

pub fn insert_block(buf: &gtk::TextBuffer, view: &gtk::TextView, text: &str, back: i32) {
    let mut iter = buf.iter_at_mark(&buf.get_insert());
    buf.insert(&mut iter, text);
    if back > 0 {
        let mut caret = buf.iter_at_mark(&buf.get_insert());
        caret.backward_chars(back);
        buf.place_cursor(&caret);
    }
    view.grab_focus();
}

pub fn toggle_line_prefix(buf: &gtk::TextBuffer, view: &gtk::TextView, prefix: &str) {
    let cursor = buf.iter_at_mark(&buf.get_insert());
    let mut start = cursor;
    start.set_line_offset(0);
    let mut end = cursor;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let line = buf.text(&start, &end, false).to_string();
    let is_list_action = matches!(prefix, "- " | "1. " | "- [ ] ");

    buf.begin_user_action();
    if is_list_action {
        let existing = parse_list_prefix(&line);
        let indent_chars = existing.as_ref().map_or(0, |p| p.indent.chars().count());
        let marker_chars = existing.as_ref().map(|p| {
            p.indent.chars().count()
                + p.marker.chars().count()
                + if p.task.is_some() { 4 } else { 0 }
        });
        let same_kind = existing.as_ref().is_some_and(|p| {
            let numbered = p.marker.chars().next().is_some_and(|c| c.is_ascii_digit());
            match prefix {
                "1. " => numbered,
                "- [ ] " => p.task.is_some(),
                _ => !numbered && p.task.is_none(),
            }
        });
        if let Some(total) = marker_chars {
            let mut s = start;
            s.forward_chars(indent_chars as i32);
            let mut e = start;
            e.forward_chars(total as i32);
            buf.delete(&mut s, &mut e);
        }
        if !same_kind {
            let mut at = buf.iter_at_mark(&buf.get_insert());
            at.set_line_offset(0);
            at.forward_chars(indent_chars as i32);
            buf.insert(&mut at, prefix);
        }
    } else if line.starts_with(prefix) {
        let mut s = start;
        let mut e = start;
        e.forward_chars(prefix.chars().count() as i32);
        buf.delete(&mut s, &mut e);
    } else {
        let mut at = start;
        buf.insert(&mut at, prefix);
    }
    buf.end_user_action();
    view.grab_focus();
}

pub fn cycle_heading(buf: &gtk::TextBuffer, view: &gtk::TextView) {
    let cursor = buf.iter_at_mark(&buf.get_insert());
    let mut start = cursor;
    start.set_line_offset(0);
    let mut end = cursor;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let line = buf.text(&start, &end, false).to_string();
    let level = heading_level(&line);

    buf.begin_user_action();
    let mut s = start;
    if level > 0 {
        let mut e = start;
        e.forward_chars(level as i32 + 1); // the #s and the space
        buf.delete(&mut s, &mut e);
    }
    let next = if level >= 3 { 0 } else { level + 1 };
    if next > 0 {
        let mut at = buf.iter_at_mark(&buf.get_insert());
        at.set_line_offset(0);
        buf.insert(&mut at, &format!("{} ", "#".repeat(next)));
    }
    buf.end_user_action();
    view.grab_focus();
}

pub fn shift_line(buf: &gtk::TextBuffer, view: &gtk::TextView, indent: bool) {
    let cursor = buf.iter_at_mark(&buf.get_insert());
    let mut start = cursor;
    start.set_line_offset(0);
    let mut end = cursor;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    let line = buf.text(&start, &end, false).to_string();
    let step = match parse_list_prefix(&line) {
        Some(p) if p.marker.chars().next().is_some_and(|c| c.is_ascii_digit()) => 3,
        _ => 2,
    };
    buf.begin_user_action();
    if indent {
        let mut at = start;
        buf.insert(&mut at, &" ".repeat(step));
    } else {
        let spaces = line.chars().take_while(|c| *c == ' ').count().min(step);
        if spaces > 0 {
            let mut s = start;
            let mut e = start;
            e.forward_chars(spaces as i32);
            buf.delete(&mut s, &mut e);
        }
    }
    buf.end_user_action();
    view.grab_focus();
}

/// Turn space-aligned columns (selection, or the block around the caret)
/// into a proper pipe table. Returns `true` when the key was consumed (also
/// when nothing looked like a table, so the shortcut never leaks through).
pub fn convert_to_table(buf: &gtk::TextBuffer, view: &gtk::TextView) -> bool {
    use aletheia_markdown::table_edit::{aligned_region, convert_aligned};
    let text = buf
        .text(&buf.start_iter(), &buf.end_iter(), false)
        .to_string();
    let lines: Vec<&str> = text.split('\n').collect();
    let (first, last) = if let Some((s, e)) = buf.selection_bounds() {
        let last = if e.starts_line() && e.line() > s.line() {
            e.line() - 1
        } else {
            e.line()
        };
        (s.line() as usize, last as usize)
    } else {
        let at = buf.iter_at_mark(&buf.get_insert()).line() as usize;
        match aligned_region(&lines, at) {
            Some(r) => r,
            None => return true,
        }
    };
    if last >= lines.len() {
        return true;
    }
    let Some(table) = convert_aligned(&lines[first..=last]) else {
        return true;
    };
    let (Some(mut start), Some(mut end)) = (
        buf.iter_at_line(first as i32),
        buf.iter_at_line(last as i32),
    ) else {
        return true;
    };
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    buf.begin_user_action();
    buf.delete(&mut start, &mut end);
    buf.insert(&mut start, &table);
    buf.end_user_action();
    view.grab_focus();
    true
}
