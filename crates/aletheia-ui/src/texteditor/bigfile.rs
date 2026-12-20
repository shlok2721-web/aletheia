//! GTK-free planning for **lazy / progressive loading of big files**.
//!
//! The text editor never reads a large file into the `GtkTextBuffer` in one
//! go. The plan, implemented by `doc.rs`:
//!
//! 1. Read the first ~160 KiB (cut after a newline) on the UI thread and show
//!    it at once — the tab is usable immediately.
//! 2. A background thread scans the rest of the file once and produces a
//!    **chunk index** ([`Chunk`]: byte offset, length and *line count* of each
//!    ~256 KiB piece, always cut right after a `\n`).
//! 3. For every chunk that is not loaded yet the buffer gets a *placeholder*:
//!    exactly as many empty lines as the chunk has lines. Line numbers, the
//!    scrollbar range and "go to line N" are therefore right from the start.
//! 4. Real text replaces the placeholders chunk by chunk. [`pick_next`] decides
//!    the order: whatever is on screen first, then outward from the viewport —
//!    so scrolling or jumping somewhere makes that spot load right away while
//!    the rest keeps filling in behind it.

use std::io::{self, Read};

/// Files up to this size are simply read in one go.
pub const SMALL_FILE_BYTES: u64 = 1024 * 1024;
/// Size of the first, synchronously loaded piece.
pub const FIRST_CHUNK_BYTES: usize = 160 * 1024;
/// Target size of every later chunk (they end at the next newline).
pub const CHUNK_BYTES: usize = 256 * 1024;
/// Above this size syntax highlighting is switched off (it would only burn CPU).
pub const HIGHLIGHT_MAX_BYTES: u64 = 96 * 1024 * 1024;

/// One loadable piece of the file. Always starts at the beginning of a line
/// and (except for the last one) ends right after a `\n`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chunk {
    pub offset: u64,
    pub len: usize,
    /// 0-based line this chunk starts on.
    pub first_line: usize,
    /// Number of `\n` inside the chunk (= lines it spans).
    pub newlines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChunkState {
    /// Only a placeholder (or not even that yet) is in the buffer.
    Pending,
    /// Handed to the reader thread.
    Requested,
    /// Real text is in the buffer.
    Loaded,
}

#[derive(Clone, Debug, Default)]
pub struct ChunkIndex {
    chunks: Vec<Chunk>,
}

impl ChunkIndex {
    pub fn new(chunks: Vec<Chunk>) -> Self {
        Self { chunks }
    }

    pub fn len(&self) -> usize {
        self.chunks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.chunks.is_empty()
    }

    pub fn get(&self, i: usize) -> Option<Chunk> {
        self.chunks.get(i).copied()
    }

    pub fn total_lines(&self) -> usize {
        self.chunks
            .last()
            .map(|c| c.first_line + c.newlines + 1)
            .unwrap_or(1)
    }

    /// Index of the chunk that contains 0-based `line` (clamped).
    pub fn chunk_for_line(&self, line: usize) -> usize {
        if self.chunks.is_empty() {
            return 0;
        }
        let after = self.chunks.partition_point(|c| c.first_line <= line);
        after.saturating_sub(1).min(self.chunks.len() - 1)
    }
}

pub fn count_newlines(bytes: &[u8]) -> usize {
    bytes.iter().filter(|&&b| b == b'\n').count()
}

/// Read the first piece of a file: about `target` bytes, cut after the last
/// newline read (a line longer than `target` is read to its end). Returns the
/// bytes and whether the end of the file was reached.
pub fn read_first_chunk<R: Read>(r: &mut R, target: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut buf = Vec::with_capacity(target + 4096);
    let mut eof = false;
    loop {
        let want = if buf.len() < target {
            target - buf.len()
        } else {
            64 * 1024
        };
        let n = r.by_ref().take(want as u64).read_to_end(&mut buf)?;
        if n < want {
            eof = true;
            break;
        }
        if buf.len() >= target && buf.contains(&b'\n') {
            break;
        }
    }
    if !eof {
        if let Some(p) = buf.iter().rposition(|&b| b == b'\n') {
            buf.truncate(p + 1);
        }
    }
    Ok((buf, eof))
}

/// Scan `r` (positioned at `start_offset`, which is the start of line
/// `start_line`) to its end and cut it into chunks of about `target` bytes.
pub fn build_index<R: Read>(
    mut r: R,
    start_offset: u64,
    start_line: usize,
    target: usize,
) -> io::Result<Vec<Chunk>> {
    let mut chunks = Vec::new();
    let mut buf = vec![0u8; 1 << 20];
    let (mut offset, mut line) = (start_offset, start_line);
    let (mut cur_len, mut cur_nl) = (0usize, 0usize);
    loop {
        let n = match r.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) => return Err(e),
        };
        let mut start = 0usize;
        while let Some(i) = buf[start..n].iter().position(|&b| b == b'\n') {
            let end = start + i + 1;
            cur_len += end - start;
            cur_nl += 1;
            start = end;
            if cur_len >= target {
                chunks.push(Chunk {
                    offset,
                    len: cur_len,
                    first_line: line,
                    newlines: cur_nl,
                });
                offset += cur_len as u64;
                line += cur_nl;
                cur_len = 0;
                cur_nl = 0;
            }
        }
        cur_len += n - start;
    }
    if cur_len > 0 {
        chunks.push(Chunk {
            offset,
            len: cur_len,
            first_line: line,
            newlines: cur_nl,
        });
    }
    Ok(chunks)
}

/// Which chunk to fetch next. `lo..=hi` are the chunks on screen; only chunks
/// below `ready` (those that already have a placeholder) can be applied.
/// Visible chunks first, then outward from the viewport (forward first, since
/// that is the reading direction).
pub fn pick_next(states: &[ChunkState], lo: usize, hi: usize, ready: usize) -> Option<usize> {
    let limit = ready.min(states.len());
    if limit == 0 {
        return None;
    }
    let (lo, hi) = (lo.min(limit - 1), hi.min(limit - 1).max(lo.min(limit - 1)));
    if let Some(i) = (lo..=hi).find(|&i| states[i] == ChunkState::Pending) {
        return Some(i);
    }
    for d in 1..limit {
        let fwd = hi + d;
        if fwd < limit && states[fwd] == ChunkState::Pending {
            return Some(fwd);
        }
        if let Some(back) = lo.checked_sub(d) {
            if states[back] == ChunkState::Pending {
                return Some(back);
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sample(lines: usize) -> Vec<u8> {
        let mut v = Vec::new();
        for i in 0..lines {
            v.extend_from_slice(format!("line number {i}\n").as_bytes());
        }
        v
    }

    #[test]
    fn index_covers_whole_file_and_counts_lines() {
        let data = sample(10_000);
        let chunks = build_index(Cursor::new(&data), 0, 0, 4096).unwrap();
        assert!(chunks.len() > 10);
        assert_eq!(chunks.iter().map(|c| c.len).sum::<usize>(), data.len());
        assert_eq!(chunks.iter().map(|c| c.newlines).sum::<usize>(), 10_000);
        let mut off = 0u64;
        let mut line = 0usize;
        for c in &chunks {
            assert_eq!(c.offset, off);
            assert_eq!(c.first_line, line);
            // every chunk ends right after a newline
            assert_eq!(data[(c.offset as usize) + c.len - 1], b'\n');
            off += c.len as u64;
            line += c.newlines;
        }
    }

    #[test]
    fn last_chunk_without_trailing_newline() {
        let data = b"a\nb\nc".to_vec();
        let chunks = build_index(Cursor::new(&data), 0, 0, 2).unwrap();
        assert_eq!(chunks.iter().map(|c| c.len).sum::<usize>(), 5);
        let idx = ChunkIndex::new(chunks);
        assert_eq!(idx.total_lines(), 3);
    }

    #[test]
    fn first_chunk_then_index_is_seamless() {
        let data = sample(5_000);
        let (first, eof) = read_first_chunk(&mut Cursor::new(&data), 1000).unwrap();
        assert!(!eof);
        assert_eq!(*first.last().unwrap(), b'\n');
        let nl = count_newlines(&first);
        let rest = build_index(
            Cursor::new(&data[first.len()..]),
            first.len() as u64,
            nl,
            4096,
        )
        .unwrap();
        assert_eq!(rest[0].first_line, nl);
        assert_eq!(
            first.len() + rest.iter().map(|c| c.len).sum::<usize>(),
            data.len()
        );
    }

    #[test]
    fn first_chunk_reads_through_a_long_line() {
        let mut data = vec![b'x'; 5000];
        data.extend_from_slice(b"\nrest\n");
        let (first, eof) = read_first_chunk(&mut Cursor::new(&data), 100).unwrap();
        assert!(!eof);
        assert_eq!(first.len(), 5001);
    }

    #[test]
    fn chunk_for_line_binary_search() {
        let data = sample(1000);
        let idx = ChunkIndex::new(build_index(Cursor::new(&data), 0, 0, 2048).unwrap());
        assert_eq!(idx.chunk_for_line(0), 0);
        let last = idx.len() - 1;
        assert_eq!(idx.chunk_for_line(999), last);
        assert_eq!(idx.chunk_for_line(1_000_000), last);
        for i in 0..idx.len() {
            let c = idx.get(i).unwrap();
            assert_eq!(idx.chunk_for_line(c.first_line), i);
            assert_eq!(
                idx.chunk_for_line(c.first_line + c.newlines.saturating_sub(1)),
                i
            );
        }
    }

    #[test]
    fn pick_next_prefers_visible_then_nearest() {
        use ChunkState::*;
        let mut s = vec![Loaded, Pending, Pending, Pending, Pending, Pending];
        assert_eq!(pick_next(&s, 3, 3, 6), Some(3));
        s[3] = Requested;
        assert_eq!(pick_next(&s, 3, 3, 6), Some(4)); // forward before backward
        s[4] = Loaded;
        s[5] = Loaded;
        assert_eq!(pick_next(&s, 3, 3, 6), Some(2));
        // chunks without a placeholder yet are not eligible
        assert_eq!(pick_next(&[Loaded, Pending, Pending], 0, 0, 1), None);
        assert_eq!(pick_next(&[Loaded, Loaded], 0, 0, 2), None);
    }
}
