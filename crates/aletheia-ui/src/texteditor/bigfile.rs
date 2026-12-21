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

use std::io::{self, BufRead, Read};

/// Files up to this size are simply read in one go.
pub const SMALL_FILE_BYTES: u64 = 64 * 1024 * 1024;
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

    #[allow(dead_code)]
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

/// Read at least `target` bytes, then finish the current line without pulling
/// any bytes from the following line into the returned chunk. A line longer
/// than `target` is therefore read to its next newline (or EOF). Returns the
/// bytes and whether EOF is already at the returned boundary.
pub fn read_first_chunk<R: BufRead>(r: &mut R, target: usize) -> io::Result<(Vec<u8>, bool)> {
    let mut buf = Vec::with_capacity(target.saturating_add(4096));

    loop {
        // If the target landed exactly on a line boundary, do not read another
        // line just to discover whether the file has more content.
        let boundary = buf.len() >= target && buf.last() == Some(&b'\n');
        let (eof, done) = fill_buf_retry(r, |available| {
            if boundary {
                return (0, (available.is_empty(), true));
            }
            if available.is_empty() {
                return (0, (true, true));
            }

            if buf.len() < target {
                let take = (target - buf.len()).min(available.len());
                buf.extend_from_slice(&available[..take]);
                return (take, (false, false));
            }

            // The target falls inside a line. Consume only through its next
            // newline so the first chunk stays line-aligned and in sync.
            if let Some(newline) = available.iter().position(|&byte| byte == b'\n') {
                let take = newline + 1;
                buf.extend_from_slice(&available[..take]);
                return (take, (false, false));
            }

            let take = available.len();
            buf.extend_from_slice(available);
            (take, (false, false))
        })?;
        if done {
            return Ok((buf, eof));
        }
    }
}

/// Retry interruptions while processing a buffered reader slice.
fn fill_buf_retry<R: BufRead, T>(
    reader: &mut R,
    mut process: impl FnMut(&[u8]) -> (usize, T),
) -> io::Result<T> {
    loop {
        match reader.fill_buf() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
            Ok(available) => {
                let (consume, result) = process(available);
                reader.consume(consume);
                return Ok(result);
            }
        }
    }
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

    #[test]
    fn small_file_threshold_matches_the_documented_64_mib_limit() {
        assert_eq!(SMALL_FILE_BYTES, 64 * 1024 * 1024);
    }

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
        let mut cursor = Cursor::new(&data);
        let (first, eof) = read_first_chunk(&mut cursor, 100).unwrap();

        assert_eq!(first.len(), 5001);
        assert!(!eof);
        assert_eq!(cursor.position(), 5001);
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
    fn empty_and_single_line_files_are_indexed_without_losing_bytes() {
        let empty = build_index(Cursor::new(b""), 0, 0, 16).unwrap();
        assert!(empty.is_empty());
        assert_eq!(ChunkIndex::new(empty).total_lines(), 1);

        let data = b"a single line without a newline";
        let chunks = build_index(Cursor::new(data), 0, 0, 4).unwrap();
        assert_eq!(chunks.len(), 1);
        assert_eq!(chunks[0].offset, 0);
        assert_eq!(chunks[0].len, data.len());
        assert_eq!(chunks[0].newlines, 0);
        assert_eq!(ChunkIndex::new(chunks).total_lines(), 1);
    }

    #[test]
    fn chunk_layout_is_lossless_for_many_target_sizes() {
        let mut data = Vec::new();
        for line in 0..500 {
            let text = format!("line {line}: {}\r\n", "x".repeat(line % 37));
            data.extend_from_slice(text.as_bytes());
        }

        for target in 1..96 {
            let chunks = build_index(Cursor::new(&data), 17, 8, target).unwrap();
            let mut reconstructed = Vec::with_capacity(data.len());
            let mut expected_offset = 17u64;
            let mut expected_line = 8usize;

            for (i, chunk) in chunks.iter().enumerate() {
                assert_eq!(chunk.offset, expected_offset);
                assert_eq!(chunk.first_line, expected_line);

                let start = (chunk.offset - 17) as usize;
                let end = start + chunk.len;
                reconstructed.extend_from_slice(&data[start..end]);
                expected_offset += chunk.len as u64;
                expected_line += chunk.newlines;

                if i + 1 < chunks.len() {
                    assert_eq!(data[end - 1], b'\n');
                }
            }

            assert_eq!(reconstructed, data);
            assert_eq!(expected_offset, 17 + data.len() as u64);
            assert_eq!(expected_line, 8 + count_newlines(&data));
        }
    }

    #[test]
    fn index_respects_nonzero_start_offset_and_line() {
        let rest = b"two\nthree\nfour";
        let chunks = build_index(Cursor::new(rest), 123, 42, 4).unwrap();

        assert_eq!(chunks.first().unwrap().offset, 123);
        assert_eq!(chunks.first().unwrap().first_line, 42);
        assert_eq!(
            chunks.iter().map(|chunk| chunk.len).sum::<usize>(),
            rest.len()
        );
        assert_eq!(chunks.last().unwrap().first_line, 44);
    }

    #[test]
    fn index_handles_short_reads_and_newlines_at_read_boundaries() {
        struct ShortReader {
            inner: Cursor<Vec<u8>>,
            max_read: usize,
        }

        impl Read for ShortReader {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                let limit = buf.len().min(self.max_read);
                self.inner.read(&mut buf[..limit])
            }
        }

        let data = b"alpha\nbeta\ngamma\ndelta".to_vec();
        let reader = ShortReader {
            inner: Cursor::new(data.clone()),
            max_read: 3,
        };
        let chunks = build_index(reader, 7, 9, 5).unwrap();

        assert_eq!(
            chunks.iter().map(|chunk| chunk.len).sum::<usize>(),
            data.len()
        );
        assert_eq!(chunks.iter().map(|chunk| chunk.newlines).sum::<usize>(), 3);
        assert_eq!(chunks.first().unwrap().first_line, 9);
        assert_eq!(chunks.last().unwrap().first_line, 12);
    }

    #[test]
    fn first_chunk_handles_empty_input_and_small_files() {
        let (empty, eof) = read_first_chunk(&mut Cursor::new(b""), 32).unwrap();
        assert!(empty.is_empty());
        assert!(eof);

        let data = b"one\ntwo";
        let (first, eof) = read_first_chunk(&mut Cursor::new(data), 32).unwrap();
        assert_eq!(first.as_slice(), &data[..]);
        assert!(eof);
    }

    #[test]
    fn first_chunk_stops_at_the_next_line_and_reports_eof_at_that_boundary() {
        let mut with_more = Cursor::new(&b"long first line\nsecond line\n"[..]);
        let (first, eof) = read_first_chunk(&mut with_more, 4).unwrap();
        assert_eq!(first.as_slice(), &b"long first line\n"[..]);
        assert!(!eof);
        assert_eq!(with_more.position(), first.len() as u64);

        let mut exact_file = Cursor::new(&b"one line\n"[..]);
        let (first, eof) = read_first_chunk(&mut exact_file, 9).unwrap();
        assert_eq!(first.as_slice(), &b"one line\n"[..]);
        assert!(eof);
        assert_eq!(exact_file.position(), first.len() as u64);
    }

    #[test]
    fn first_chunk_retries_interrupted_buffer_reads() {
        struct InterruptedOnce<R> {
            inner: R,
            interrupted: bool,
        }

        impl<R: Read> Read for InterruptedOnce<R> {
            fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
                self.inner.read(buf)
            }
        }

        impl<R: BufRead> BufRead for InterruptedOnce<R> {
            fn fill_buf(&mut self) -> io::Result<&[u8]> {
                if !self.interrupted {
                    self.interrupted = true;
                    return Err(io::Error::from(io::ErrorKind::Interrupted));
                }
                self.inner.fill_buf()
            }

            fn consume(&mut self, amount: usize) {
                self.inner.consume(amount);
            }
        }

        let mut reader = InterruptedOnce {
            inner: Cursor::new(b"first line\nsecond line\n".to_vec()),
            interrupted: false,
        };
        let (first, eof) = read_first_chunk(&mut reader, 3).unwrap();

        assert_eq!(first.as_slice(), &b"first line\n"[..]);
        assert!(!eof);
    }

    #[test]
    fn first_chunk_keeps_only_complete_lines_when_target_splits_a_line() {
        let mut data = Vec::new();
        for _ in 0..10_000 {
            data.extend_from_slice(b"first\nsecond line\nthird\n");
        }

        for target in [1, 5, 6, 7, 17, 20, 31, 64 * 1024, 64 * 1024 + 5] {
            let (first, eof) = read_first_chunk(&mut Cursor::new(&data), target).unwrap();
            assert!(!first.is_empty());
            assert_eq!(first.last(), Some(&b'\n'));
            assert!(data.starts_with(&first));
            assert!(first.len() <= target + 64 * 1024);
            assert!(!eof);
        }
    }

    #[test]
    fn chunk_for_line_handles_empty_index_and_chunk_boundaries() {
        let empty = ChunkIndex::default();
        assert_eq!(empty.chunk_for_line(0), 0);

        let data = b"a\nb\nc\nd\n";
        let index = ChunkIndex::new(build_index(Cursor::new(data), 0, 0, 2).unwrap());
        for (i, chunk) in (0..index.len()).map(|i| (i, index.get(i).unwrap())) {
            assert_eq!(index.chunk_for_line(chunk.first_line), i);
            if i + 1 < index.len() {
                assert_eq!(
                    index.chunk_for_line(chunk.first_line + chunk.newlines),
                    i + 1
                );
            }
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

    #[test]
    fn pick_next_clamps_out_of_range_and_reversed_viewports() {
        use ChunkState::*;
        let states = [Loaded, Loaded, Pending, Requested];

        assert_eq!(pick_next(&states, 99, 99, states.len()), Some(2));
        assert_eq!(pick_next(&states, 3, 1, states.len()), Some(2));
        assert_eq!(pick_next(&states, 0, 0, 2), None);
        assert_eq!(pick_next(&states, 0, 0, 0), None);
    }
}
