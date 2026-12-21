//! Glue between the rendered-table editing of `aletheia-render-gtk` and a
//! Markdown source buffer. Used by both the notes editor and the text
//! editor, so a table cell is edited the same way in each: the cell's raw
//! Markdown is shown, and the committed text is written back into *only that
//! cell's line* of the source (one undo step), then the view re-renders.

use aletheia_markdown::table_edit::{cell_raw, find_tables, replace_cell, SrcTable};
use aletheia_render_gtk::{MarkdownBuffer, TableEditHooks, TableRef};
use gtk::prelude::*;
use std::rc::Rc;

/// The source table that `r` refers to, or `None` when it can't be told
/// apart safely (the caller then declines to edit).
fn locate(text: &str, r: &TableRef) -> Option<SrcTable> {
    let tables = find_tables(text);
    let matches = |t: &SrcTable| {
        t.n_body == r.n_body && aletheia_markdown::table_edit::signature(&t.header) == r.sig
    };
    // Same position and same shape: the normal case.
    if let Some(t) = tables.get(r.ordinal).filter(|t| matches(t)) {
        return Some(t.clone());
    }
    // Positions can shift (e.g. an HTML table earlier): accept a unique match.
    let mut found = tables.iter().filter(|t| matches(t));
    match (found.next(), found.next()) {
        (Some(t), None) => Some(t.clone()),
        _ => None,
    }
}

fn buffer_text(buf: &gtk::TextBuffer) -> String {
    buf.text(&buf.start_iter(), &buf.end_iter(), false)
        .to_string()
}

/// Replace line `line` of `buf` with `new_line` (as one undoable action).
fn set_line(buf: &gtk::TextBuffer, line: usize, new_line: &str) -> bool {
    let Some(mut start) = buf.iter_at_line(line as i32) else {
        return false;
    };
    let mut end = start;
    if !end.ends_line() {
        end.forward_to_line_end();
    }
    buf.begin_user_action();
    buf.delete(&mut start, &mut end);
    buf.insert(&mut start, new_line);
    buf.end_user_action();
    true
}

/// Make the table cells of `md` editable, writing changes into `source`.
/// `can_edit` is asked each time (a still-loading or read-only buffer says
/// no). After a change `rerender(new_text)` must re-render the view.
pub fn enable(
    md: &MarkdownBuffer,
    source: gtk::TextBuffer,
    can_edit: Rc<dyn Fn() -> bool>,
    rerender: Rc<dyn Fn(&str)>,
) {
    let cell_source = {
        let (source, can_edit) = (source.clone(), can_edit.clone());
        Rc::new(
            move |r: &TableRef, row: usize, col: usize| -> Option<String> {
                if !can_edit() {
                    return None;
                }
                let text = buffer_text(&source);
                let table = locate(&text, r)?;
                cell_raw(&text, &table, row, col)
            },
        )
    };
    let commit = {
        let source = source.clone();
        Rc::new(
            move |r: &TableRef, row: usize, col: usize, new_text: &str| -> bool {
                if !can_edit() {
                    return false;
                }
                let text = buffer_text(&source);
                let Some(table) = locate(&text, r) else {
                    return false;
                };
                let Some((line, new_line)) = replace_cell(&text, &table, row, col, new_text) else {
                    return false;
                };
                if !set_line(&source, line, &new_line) {
                    return false;
                }
                rerender(&buffer_text(&source));
                true
            },
        )
    };
    md.set_table_edit(TableEditHooks {
        cell_source,
        commit,
    });
}
