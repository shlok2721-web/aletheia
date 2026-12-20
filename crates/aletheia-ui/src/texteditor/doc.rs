//! One open file: a `sourceview5` buffer + view, and the progressive loader.
//!
//! See `bigfile.rs` for the overall plan. This file is the GTK side of it:
//!
//! * small files (≤ 1 MiB) are read and shown synchronously;
//! * big files show their first ~160 KiB immediately; a background thread
//!   indexes the rest, the buffer is padded with one empty line per not-yet-
//!   loaded line (so line numbers and the scrollbar are right), and a 12 ms
//!   timer swaps real text in, **viewport first**. Jumping (Ctrl+G, `NN%`,
//!   dragging the scrollbar, a restored position) just changes what the
//!   viewport is, so the destination fills in on the very next ticks while the
//!   remaining chunks keep loading outward from there.
//! * the buffer is read-only (and undo is off) until every chunk is in, so the
//!   placeholders can never be edited or saved by accident.
//!
//! Syntax colours come from the generated GtkSourceView scheme
//! (`aletheia_render_gtk::scheme`), i.e. the same palette as the rendered view.

use super::bigfile::{self, Chunk, ChunkIndex, ChunkState};
use crate::widgets::add_search_tags;
use gtk::prelude::*;
use sourceview5::prelude::*;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

const TICK_MS: u64 = 12;
/// Time one timer tick may spend on placeholder inserts.
const PLACEHOLDER_BUDGET: Duration = Duration::from_millis(5);
/// Time one tick may spend swapping real text in (at least one chunk always is).
const APPLY_BUDGET: Duration = Duration::from_millis(8);
const MAX_IN_FLIGHT: usize = 2;

#[derive(Clone, Copy, Debug)]
pub enum DocEvent {
    Dirty(bool),
    Cursor,
    Progress,
    Finished,
}

pub type DocHook = Rc<dyn Fn(&Path, DocEvent)>;

/// Where to go once the target region exists.
#[derive(Clone, Copy, Debug)]
pub enum Jump {
    /// 0-based lines: place the cursor on `cursor`, scroll `top` to the top
    /// (when both are equal the line is shown a quarter of the way down).
    Line { cursor: usize, top: usize },
    /// 0.0 = first line, 1.0 = last line.
    Fraction(f64),
}

enum Msg {
    Index(io::Result<Vec<Chunk>>),
    Chunk(usize, io::Result<Vec<u8>>),
}

struct Req {
    idx: usize,
    offset: u64,
    len: usize,
}

struct Loader {
    rx: Receiver<Msg>,
    req_tx: Sender<Req>,
    first: Chunk,
    index: ChunkIndex,
    have_index: bool,
    states: Vec<ChunkState>,
    /// Start-of-chunk marks (left gravity), one per chunk that has a
    /// placeholder (or real text) in the buffer. `marks[0]` is the buffer start.
    marks: Vec<gtk::TextMark>,
    ready: VecDeque<(usize, Vec<u8>)>,
    in_flight: usize,
    loaded: usize,
    last_reported: f64,
}

enum Step {
    Continue,
    Done,
    Fail(String),
    Gone,
}

pub struct Doc {
    pub path: PathBuf,
    pub buffer: sourceview5::Buffer,
    pub view: sourceview5::View,
    pub scroller: gtk::ScrolledWindow,
    pub match_tag: gtk::TextTag,
    pub active_tag: gtk::TextTag,
    hook: DocHook,
    suppress: Rc<Cell<bool>>,
    dirty: Rc<Cell<bool>>,
    loading: Cell<bool>,
    progress: Cell<f64>,
    /// Why this document can't be edited / saved (not UTF-8, read error, …).
    blocked: RefCell<Option<String>>,
    pending_jump: RefCell<Option<Jump>>,
    /// While set, the viewport is treated as being around this line (a jump
    /// scrolls asynchronously; this makes its chunk load without waiting).
    jump_focus: Cell<Option<(usize, u8)>>,
    /// Re-apply the jump's scroll once the chunk it landed in has real text.
    last_jump_top: Cell<Option<usize>>,
    restore: Cell<(usize, usize)>,
    loader: RefCell<Option<Loader>>,
}

impl Doc {
    pub fn new(
        path: &Path,
        scheme: Option<&sourceview5::StyleScheme>,
        restore: (usize, usize),
        hook: DocHook,
    ) -> Rc<Self> {
        let buffer = sourceview5::Buffer::new(None::<&gtk::TextTagTable>);
        buffer.set_enable_undo(false);
        if let Some(lang) = sourceview5::LanguageManager::default().guess_language(Some(path), None)
        {
            buffer.set_language(Some(&lang));
        }
        if let Some(s) = scheme {
            buffer.set_style_scheme(Some(s));
        }
        buffer.set_highlight_syntax(true);
        buffer.set_highlight_matching_brackets(true);

        let view = sourceview5::View::with_buffer(&buffer);
        view.set_show_line_numbers(true);
        view.set_highlight_current_line(true);
        view.set_tab_width(4);
        view.set_auto_indent(true);
        view.set_monospace(true);
        view.set_smart_home_end(sourceview5::SmartHomeEndType::Before);
        view.set_wrap_mode(gtk::WrapMode::WordChar);
        view.set_top_margin(8);
        view.set_bottom_margin(32);
        view.set_left_margin(8);
        view.set_right_margin(16);
        view.set_editable(false);
        view.add_css_class("al-editor-textview");
        view.add_css_class("al-textedit-view");

        let scroller = gtk::ScrolledWindow::builder()
            .child(&view)
            .hexpand(true)
            .vexpand(true)
            .hscrollbar_policy(gtk::PolicyType::Never)
            .vscrollbar_policy(gtk::PolicyType::Always)
            .overlay_scrolling(false)
            .css_classes(["al-textedit-scroller"])
            .build();

        let (match_tag, active_tag) =
            add_search_tags(buffer.upcast_ref::<gtk::TextBuffer>(), "al-te-find");

        let suppress = Rc::new(Cell::new(false));
        let dirty = Rc::new(Cell::new(false));
        {
            let (suppress, dirty, hook, path) = (
                suppress.clone(),
                dirty.clone(),
                hook.clone(),
                path.to_path_buf(),
            );
            buffer.connect_changed(move |_| {
                if suppress.get() {
                    return;
                }
                if !dirty.replace(true) {
                    hook(&path, DocEvent::Dirty(true));
                }
            });
        }
        {
            let (hook, path) = (hook.clone(), path.to_path_buf());
            buffer.connect_cursor_position_notify(move |_| hook(&path, DocEvent::Cursor));
        }

        Rc::new(Self {
            path: path.to_path_buf(),
            buffer,
            view,
            scroller,
            match_tag,
            active_tag,
            hook,
            suppress,
            dirty,
            loading: Cell::new(false),
            progress: Cell::new(0.0),
            blocked: RefCell::new(None),
            pending_jump: RefCell::new(None),
            jump_focus: Cell::new(None),
            last_jump_top: Cell::new(None),
            restore: Cell::new(restore),
            loader: RefCell::new(None),
        })
    }

    // --- queries ---------------------------------------------------------

    pub fn is_dirty(&self) -> bool {
        self.dirty.get()
    }

    pub fn is_loading(&self) -> bool {
        self.loading.get()
    }

    pub fn progress(&self) -> f64 {
        self.progress.get()
    }

    pub fn blocked_reason(&self) -> Option<String> {
        self.blocked.borrow().clone()
    }

    pub fn language_name(&self) -> String {
        self.buffer
            .language()
            .map(|l| l.name().to_string())
            .unwrap_or_else(|| "Plain text".to_string())
    }

    /// 0-based line of the caret.
    pub fn cursor_line(&self) -> usize {
        self.buffer
            .iter_at_mark(&self.buffer.get_insert())
            .line()
            .max(0) as usize
    }

    /// 1-based `(line, visual column)` for the status bar.
    pub fn cursor_pos(&self) -> (usize, usize) {
        let it = self.buffer.iter_at_mark(&self.buffer.get_insert());
        (
            it.line().max(0) as usize + 1,
            self.view.visual_column(&it) as usize + 1,
        )
    }

    pub fn total_lines(&self) -> usize {
        self.buffer.line_count().max(1) as usize
    }

    /// 0-based first visible line, or the restored one if the view isn't
    /// laid out yet (so closing a never-shown tab keeps its position).
    pub fn top_line(&self) -> usize {
        let rect = self.view.visible_rect();
        if rect.height() <= 1 {
            return self.restore.get().1;
        }
        self.view
            .iter_at_location(rect.x(), rect.y())
            .map(|i| i.line().max(0) as usize)
            .unwrap_or(0)
    }

    /// `(cursor line, top line)` to persist. A document that was never laid
    /// out (restored tab nobody looked at) or whose jump is still pending
    /// keeps the position it was restored with.
    pub fn saved_position(&self) -> (usize, usize) {
        if self.pending_jump.borrow().is_some() || self.view.visible_rect().height() <= 1 {
            self.restore.get()
        } else {
            (self.cursor_line(), self.top_line())
        }
    }

    pub fn status_text(&self) -> Option<String> {
        if let Some(b) = self.blocked.borrow().as_ref() {
            return Some(b.clone());
        }
        if self.loading.get() {
            let pct = (self.progress.get() * 100.0).floor() as u32;
            return Some(format!("Loading {pct}% · read-only until loaded"));
        }
        None
    }

    pub fn focus(&self) {
        self.view.grab_focus();
    }

    // --- loading ---------------------------------------------------------

    /// Read the file. Call once, when the tab is first shown.
    pub fn load(self: &Rc<Self>) {
        let size = match std::fs::metadata(&self.path) {
            Ok(m) => m.len(),
            // A path that doesn't exist yet is a new, empty file: it is
            // created by the first save.
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                self.set_initial_text(b"");
                self.finish();
                return;
            }
            Err(e) => return self.fail(format!("Could not open {}: {e}", self.path.display())),
        };
        if size > bigfile::HIGHLIGHT_MAX_BYTES {
            self.buffer.set_highlight_syntax(false);
            self.buffer.set_highlight_matching_brackets(false);
        }

        if size <= bigfile::SMALL_FILE_BYTES {
            match std::fs::read(&self.path) {
                Ok(bytes) => {
                    self.set_initial_text(&bytes);
                    self.finish();
                    let (c, t) = self.restore.get();
                    if (c, t) != (0, 0) {
                        self.apply_jump(c, t);
                    }
                }
                Err(e) => self.fail(format!("Could not read {}: {e}", self.path.display())),
            }
            return;
        }

        let mut file = match File::open(&self.path) {
            Ok(f) => f,
            Err(e) => return self.fail(format!("Could not open {}: {e}", self.path.display())),
        };
        let (first, eof) = match bigfile::read_first_chunk(&mut file, bigfile::FIRST_CHUNK_BYTES) {
            Ok(r) => r,
            Err(e) => return self.fail(format!("Could not read {}: {e}", self.path.display())),
        };
        self.loading.set(true);
        self.view.set_editable(false);
        self.set_initial_text(&first);
        if eof {
            self.finish();
            return;
        }
        drop(file);

        let first_chunk = Chunk {
            offset: 0,
            len: first.len(),
            first_line: 0,
            newlines: bigfile::count_newlines(&first),
        };

        // Background threads: one scans the rest of the file into a chunk
        // index, one serves chunk-read requests.
        let (tx, rx) = mpsc::channel::<Msg>();
        let (req_tx, req_rx) = mpsc::channel::<Req>();
        {
            let tx = tx.clone();
            let path = self.path.clone();
            std::thread::spawn(move || {
                let res = File::open(&path).and_then(|mut f| {
                    f.seek(SeekFrom::Start(first_chunk.len as u64))?;
                    bigfile::build_index(
                        f,
                        first_chunk.len as u64,
                        first_chunk.newlines,
                        bigfile::CHUNK_BYTES,
                    )
                });
                let _ = tx.send(Msg::Index(res));
            });
        }
        {
            let path = self.path.clone();
            std::thread::spawn(move || {
                let mut file = File::open(&path);
                while let Ok(req) = req_rx.recv() {
                    let res = match file.as_mut() {
                        Ok(f) => read_at(f, req.offset, req.len),
                        Err(e) => Err(io::Error::new(e.kind(), e.to_string())),
                    };
                    if tx.send(Msg::Chunk(req.idx, res)).is_err() {
                        break;
                    }
                }
            });
        }

        let start_mark = self
            .buffer
            .create_mark(None, &self.buffer.start_iter(), true);
        *self.loader.borrow_mut() = Some(Loader {
            rx,
            req_tx,
            first: first_chunk,
            index: ChunkIndex::default(),
            have_index: false,
            states: Vec::new(),
            marks: vec![start_mark],
            ready: VecDeque::new(),
            in_flight: 0,
            loaded: 1,
            last_reported: 0.0,
        });
        let (c, t) = self.restore.get();
        if (c, t) != (0, 0) {
            *self.pending_jump.borrow_mut() = Some(Jump::Line { cursor: c, top: t });
        }
        (self.hook)(&self.path, DocEvent::Progress);

        let weak = Rc::downgrade(self);
        glib::timeout_add_local(Duration::from_millis(TICK_MS), move || {
            match weak.upgrade() {
                Some(doc) => doc.tick(),
                None => glib::ControlFlow::Break,
            }
        });
    }

    fn set_initial_text(&self, bytes: &[u8]) {
        let text = String::from_utf8_lossy(bytes);
        if matches!(text, Cow::Owned(_)) {
            self.mark_lossy();
        }
        self.suppress.set(true);
        self.buffer.set_text(&text);
        self.suppress.set(false);
        self.buffer.place_cursor(&self.buffer.start_iter());
    }

    fn mark_lossy(&self) {
        let mut b = self.blocked.borrow_mut();
        if b.is_none() {
            *b = Some("Not valid UTF-8 — opened read-only (saving is disabled)".into());
        }
    }

    fn finish(&self) {
        *self.loader.borrow_mut() = None;
        self.loading.set(false);
        self.progress.set(1.0);
        self.jump_focus.set(None);
        self.last_jump_top.set(None);
        self.buffer.set_enable_undo(true);
        self.view.set_editable(self.blocked.borrow().is_none());
        // A jump that was still waiting can be applied for real now.
        if let Some(j) = self.pending_jump.borrow_mut().take() {
            let total = self.total_lines();
            let (c, t) = jump_lines(j, total);
            self.apply_jump(c, t);
        }
        (self.hook)(&self.path, DocEvent::Progress);
        (self.hook)(&self.path, DocEvent::Finished);
    }

    fn fail(&self, msg: String) {
        log::warn!("{msg}");
        *self.loader.borrow_mut() = None;
        self.loading.set(false);
        self.progress.set(1.0);
        *self.blocked.borrow_mut() = Some(msg);
        self.view.set_editable(false);
        (self.hook)(&self.path, DocEvent::Progress);
        (self.hook)(&self.path, DocEvent::Finished);
    }

    fn tick(self: &Rc<Self>) -> glib::ControlFlow {
        match self.step() {
            Step::Continue => glib::ControlFlow::Continue,
            Step::Gone => glib::ControlFlow::Break,
            Step::Done => {
                self.finish();
                glib::ControlFlow::Break
            }
            Step::Fail(m) => {
                self.fail(m);
                glib::ControlFlow::Break
            }
        }
    }

    fn step(&self) -> Step {
        let mut guard = self.loader.borrow_mut();
        let Some(l) = guard.as_mut() else {
            return Step::Gone;
        };
        let started = Instant::now();

        // 1. messages from the worker threads
        loop {
            match l.rx.try_recv() {
                Ok(Msg::Index(Ok(rest))) => {
                    let mut all = Vec::with_capacity(rest.len() + 1);
                    all.push(l.first);
                    all.extend(rest);
                    l.states = vec![ChunkState::Pending; all.len()];
                    l.states[0] = ChunkState::Loaded;
                    l.loaded = 1;
                    l.index = ChunkIndex::new(all);
                    l.have_index = true;
                }
                Ok(Msg::Index(Err(e))) => {
                    return Step::Fail(format!("Could not index {}: {e}", self.path.display()))
                }
                Ok(Msg::Chunk(idx, Ok(data))) => {
                    l.in_flight = l.in_flight.saturating_sub(1);
                    l.ready.push_back((idx, data));
                }
                Ok(Msg::Chunk(_, Err(e))) => {
                    return Step::Fail(format!(
                        "Could not read {} (changed on disk?): {e}",
                        self.path.display()
                    ))
                }
                Err(TryRecvError::Empty) | Err(TryRecvError::Disconnected) => break,
            }
        }

        // 2. placeholders: one empty line per line of every unloaded chunk
        if l.have_index {
            self.suppress.set(true);
            while l.marks.len() < l.index.len() && started.elapsed() < PLACEHOLDER_BUDGET {
                let Some(c) = l.index.get(l.marks.len()) else {
                    break;
                };
                let mut end = self.buffer.end_iter();
                let mark = self.buffer.create_mark(None, &end, true);
                l.marks.push(mark);
                if c.newlines > 0 {
                    self.buffer.insert(&mut end, &"\n".repeat(c.newlines));
                }
            }
            self.suppress.set(false);
        }

        // 3. a pending jump, as soon as its destination has a placeholder
        self.resolve_pending_jump(l);

        // 4. swap real text in (the one that is on screen was asked for first)
        let apply_started = Instant::now();
        while let Some((idx, data)) = l.ready.pop_front() {
            self.replace_chunk(l, idx, &data);
            if apply_started.elapsed() >= APPLY_BUDGET {
                break;
            }
        }

        // 5. ask for more: visible chunks first, then outward
        if l.have_index {
            let (lo, hi) = self.visible_chunks(&l.index);
            while l.in_flight < MAX_IN_FLIGHT {
                let Some(i) = bigfile::pick_next(&l.states, lo, hi, l.marks.len()) else {
                    break;
                };
                let Some(c) = l.index.get(i) else { break };
                l.states[i] = ChunkState::Requested;
                if l.req_tx
                    .send(Req {
                        idx: i,
                        offset: c.offset,
                        len: c.len,
                    })
                    .is_err()
                {
                    return Step::Fail("The file reader stopped unexpectedly".into());
                }
                l.in_flight += 1;
            }
        }

        // 6. progress / completion
        if l.have_index {
            let frac = l.loaded as f64 / l.index.len().max(1) as f64;
            self.progress.set(frac);
            if frac - l.last_reported >= 0.01 {
                l.last_reported = frac;
                (self.hook)(&self.path, DocEvent::Progress);
            }
            if l.loaded >= l.index.len() {
                return Step::Done;
            }
        }
        Step::Continue
    }

    fn replace_chunk(&self, l: &mut Loader, idx: usize, data: &[u8]) {
        let (Some(c), true) = (l.index.get(idx), idx < l.marks.len()) else {
            return;
        };
        let text = String::from_utf8_lossy(data);
        if matches!(text, Cow::Owned(_)) {
            self.mark_lossy();
        }
        let buf = &self.buffer;
        let start = buf.iter_at_mark(&l.marks[idx]);
        let end = if idx + 1 < l.marks.len() {
            buf.iter_at_mark(&l.marks[idx + 1])
        } else {
            buf.end_iter()
        };
        let (s_off, e_off) = (start.offset(), end.offset());
        let cursor = buf.cursor_position();

        self.suppress.set(true);
        let (mut s, mut e) = (start, end);
        buf.delete(&mut s, &mut e);
        let mut at = buf.iter_at_mark(&l.marks[idx]);
        buf.insert(&mut at, &text);
        // Both marks sat at the same spot after the delete; the next chunk's
        // start must end up *after* the new text.
        if idx + 1 < l.marks.len() {
            buf.move_mark(&l.marks[idx + 1], &at);
        }
        // A caret that was inside the placeholder block stays on the same line.
        if cursor >= s_off && cursor < e_off {
            let k = ((cursor - s_off) as usize).min(c.newlines);
            if let Some(it) = buf.iter_at_line((c.first_line + k) as i32) {
                buf.place_cursor(&it);
            }
        }
        self.suppress.set(false);

        if l.states[idx] != ChunkState::Loaded {
            l.states[idx] = ChunkState::Loaded;
            l.loaded += 1;
        }
        // The jump target now has its real height: scroll to it once more.
        if let Some(top) = self.last_jump_top.get() {
            if l.index.chunk_for_line(top) == idx {
                self.last_jump_top.set(None);
                self.scroll_top_to(top, false);
            }
        }
    }

    fn visible_chunks(&self, index: &ChunkIndex) -> (usize, usize) {
        if let Some((line, ticks)) = self.jump_focus.get() {
            self.jump_focus.set(if ticks > 1 {
                Some((line, ticks - 1))
            } else {
                None
            });
            let c = index.chunk_for_line(line);
            return (c, c);
        }
        let rect = self.view.visible_rect();
        let line_at = |y: i32| {
            self.view
                .iter_at_location(rect.x(), y)
                .map(|i| i.line().max(0) as usize)
        };
        let top = line_at(rect.y()).unwrap_or(0);
        let bottom = line_at(rect.y() + rect.height()).unwrap_or(top);
        (
            index.chunk_for_line(top),
            index.chunk_for_line(bottom.max(top)),
        )
    }

    // --- jumping ---------------------------------------------------------

    /// Go to a line / fraction. While the file is still loading the jump is
    /// queued until its destination has a placeholder (normally a few ms), and
    /// that destination is then loaded first.
    pub fn goto(&self, jump: Jump) {
        if self.loading.get() {
            *self.pending_jump.borrow_mut() = Some(jump);
        } else {
            let (c, t) = jump_lines(jump, self.total_lines());
            self.apply_jump(c, t);
        }
    }

    fn resolve_pending_jump(&self, l: &Loader) {
        let Some(j) = *self.pending_jump.borrow() else {
            return;
        };
        let (cursor, top) = if l.have_index {
            jump_lines(j, l.index.total_lines())
        } else {
            match j {
                Jump::Line { cursor, top } if cursor.max(top) < l.first.newlines => (cursor, top),
                _ => return,
            }
        };
        let need = cursor.max(top);
        if l.have_index && l.index.chunk_for_line(need) >= l.marks.len() {
            // Destination has no placeholder yet; remember the resolved lines.
            *self.pending_jump.borrow_mut() = Some(Jump::Line { cursor, top });
            return;
        }
        *self.pending_jump.borrow_mut() = None;
        self.jump_focus.set(Some((need, 20)));
        self.apply_jump(cursor, top);
    }

    fn apply_jump(&self, cursor: usize, top: usize) {
        let buf = &self.buffer;
        let last = (buf.line_count() - 1).max(0);
        let (c, t) = ((cursor as i32).min(last), (top as i32).min(last));
        if let Some(it) = buf.iter_at_line(c) {
            buf.place_cursor(&it);
        }
        self.scroll_top_to(t as usize, c == t);
        if self.loading.get() {
            self.last_jump_top.set(Some(t as usize));
        }
    }

    fn scroll_top_to(&self, line: usize, comfortable: bool) {
        if let Some(mut it) = self.buffer.iter_at_line(line as i32) {
            let yalign = if comfortable { 0.25 } else { 0.0 };
            self.view.scroll_to_iter(&mut it, 0.0, true, 0.0, yalign);
        }
    }

    // --- saving ----------------------------------------------------------

    pub fn save(&self) -> Result<(), String> {
        if let Some(b) = self.blocked.borrow().as_ref() {
            return Err(b.clone());
        }
        if self.loading.get() {
            return Err("The file is still loading".into());
        }
        let text = self
            .buffer
            .text(&self.buffer.start_iter(), &self.buffer.end_iter(), false);
        std::fs::write(&self.path, text.as_str())
            .map_err(|e| format!("Could not save {}: {e}", self.path.display()))?;
        if self.dirty.replace(false) {
            (self.hook)(&self.path, DocEvent::Dirty(false));
        }
        Ok(())
    }
}

fn jump_lines(j: Jump, total_lines: usize) -> (usize, usize) {
    match j {
        Jump::Line { cursor, top } => (cursor, top),
        Jump::Fraction(f) => {
            let line =
                ((total_lines.saturating_sub(1)) as f64 * f.clamp(0.0, 1.0)).round() as usize;
            (line, line)
        }
    }
}

fn read_at(f: &mut File, offset: u64, len: usize) -> io::Result<Vec<u8>> {
    f.seek(SeekFrom::Start(offset))?;
    let mut buf = vec![0u8; len];
    f.read_exact(&mut buf)?;
    Ok(buf)
}
