//! Very basic syntax checks for Python and shell scripts: unclosed quotes and
//! brackets, shell `if`/`fi`, `do`/`done`, `case`/`esac` and heredocs without
//! an end, indentation and stray spaces.
//!
//! Deliberately *not* a parser: it knows nothing about names, functions or
//! statements, and prefers staying quiet over flagging valid code. Neither
//! language has block comments; the nearest thing is an unclosed
//! `"""` / `'''` string (Python) or quote / heredoc (shell).
//!
//! Plain `std` only, no GTK: see `checker.rs` for the editor side.

use std::path::Path;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Python,
    Shell,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Issue {
    /// 0-based line.
    pub line: usize,
    /// 0-based column, in characters.
    pub col: usize,
    /// `false`: only a warning, the script still runs.
    pub error: bool,
    pub message: String,
}

/// Which checker applies, by file name or else the `#!` line.
pub fn detect(path: &Path, first_line: &str) -> Option<Lang> {
    let name = path.file_name()?.to_str()?;
    match path.extension().and_then(|e| e.to_str()) {
        Some("py" | "pyw") => return Some(Lang::Python),
        Some("sh" | "bash") => return Some(Lang::Shell),
        _ => {}
    }
    if matches!(
        name,
        ".bashrc" | ".bash_profile" | ".bash_aliases" | ".profile"
    ) {
        return Some(Lang::Shell);
    }
    let shebang = first_line.strip_prefix("#!")?;
    let mut words = shebang.split_whitespace();
    let mut program = words.next()?.rsplit('/').next()?;
    if program == "env" {
        program = words.find(|w| !w.starts_with('-'))?;
    }
    if program.starts_with("python") {
        Some(Lang::Python)
    } else if matches!(program, "sh" | "bash" | "dash" | "ksh") {
        Some(Lang::Shell)
    } else {
        None
    }
}

/// All problems found, ordered by position.
pub fn check(lang: Lang, text: &str) -> Vec<Issue> {
    let mut out = Vec::new();
    match lang {
        Lang::Python => python(text, &mut out),
        Lang::Shell => Shell::default().run(text, &mut out),
    }
    out.sort_by_key(|i| (i.line, i.col));
    out
}

fn push(out: &mut Vec<Issue>, line: usize, col: usize, error: bool, message: impl Into<String>) {
    out.push(Issue {
        line,
        col,
        error,
        message: message.into(),
    });
}

fn trailing_space(out: &mut Vec<Issue>, line: usize, text: &str) {
    let trimmed = text.trim_end_matches([' ', '\t']);
    // Blank lines are left alone: auto-indent leaves spaces on them.
    if !trimmed.is_empty() && trimmed.len() < text.len() {
        push(out, line, trimmed.chars().count(), false, "Trailing space");
    }
}

// --- Python -------------------------------------------------------------

struct PyString {
    quote: char,
    triple: bool,
    line: usize,
    col: usize,
}

fn python(text: &str, out: &mut Vec<Issue>) {
    let mut string: Option<PyString> = None;
    let mut brackets: Vec<(char, usize, usize)> = Vec::new();
    let mut continued = false;
    // (width with tab = 8, width with tab = 1): if the two disagree about
    // which of two lines is deeper, tabs and spaces are mixed badly.
    let mut indents: Vec<(usize, usize)> = vec![(0, 0)];
    // Line of a `:` still waiting for its indented block.
    let mut opener: Option<usize> = None;
    let mut last_code = ' ';

    for (n, raw) in text.split('\n').enumerate() {
        let line = raw.strip_suffix('\r').unwrap_or(raw);
        let c: Vec<char> = line.chars().collect();

        if string.is_none() && brackets.is_empty() && !continued {
            last_code = ' ';
            let lead = c
                .iter()
                .take_while(|&&ch| matches!(ch, ' ' | '\t' | '\x0c'))
                .count();
            if c.get(lead).is_some_and(|&ch| ch != '#') {
                let width = c[..lead].iter().fold((0, 0), |(a, b), &ch| match ch {
                    '\t' => (a / 8 * 8 + 8, b + 1),
                    '\x0c' => (0, 0),
                    _ => (a + 1, b + 1),
                });
                py_indent(out, n, lead, width, &mut indents, opener.take().is_some());
            }
        }
        continued = false;

        let mut i = 0;
        while i < c.len() {
            let ch = c[i];
            if let Some(s) = &string {
                if ch == '\\' {
                    continued = i + 1 == c.len();
                    i += 2;
                    continue;
                }
                let closes = ch == s.quote
                    && (!s.triple || (c.get(i + 1) == Some(&ch) && c.get(i + 2) == Some(&ch)));
                if closes {
                    i += if s.triple { 3 } else { 1 };
                    string = None;
                    last_code = ch;
                } else {
                    i += 1;
                }
                continue;
            }
            match ch {
                '#' => break,
                '"' | '\'' => {
                    let triple = c.get(i + 1) == Some(&ch) && c.get(i + 2) == Some(&ch);
                    string = Some(PyString {
                        quote: ch,
                        triple,
                        line: n,
                        col: i,
                    });
                    i += if triple { 3 } else { 1 };
                    continue;
                }
                '(' | '[' | '{' => brackets.push((ch, n, i)),
                ')' | ']' | '}' => close_bracket(out, &mut brackets, ch, n, i),
                '\\' => {
                    if i + 1 == c.len() {
                        continued = true;
                    } else {
                        push(
                            out,
                            n,
                            i,
                            true,
                            "Nothing may follow a line-continuation `\\`",
                        );
                    }
                    break;
                }
                _ => {}
            }
            if !ch.is_whitespace() {
                last_code = ch;
            }
            i += 1;
        }

        if string.as_ref().is_some_and(|s| !s.triple) && !continued {
            if let Some(s) = string.take() {
                push(
                    out,
                    s.line,
                    s.col,
                    true,
                    format!("Quote {} is not closed", s.quote),
                );
            }
        }
        if string.is_none() {
            trailing_space(out, n, line);
            if brackets.is_empty() && !continued && last_code == ':' {
                opener = Some(n);
                last_code = ' ';
            }
        }
    }

    if let Some(s) = string {
        let q = s.quote.to_string().repeat(3);
        push(
            out,
            s.line,
            s.col,
            true,
            format!("{q} string is never closed"),
        );
    }
    for (b, line, col) in brackets {
        push(out, line, col, true, format!("`{b}` is never closed"));
    }
    if let Some(line) = opener {
        push(
            out,
            line,
            0,
            true,
            "Expected an indented block after this `:`",
        );
    }
}

fn py_indent(
    out: &mut Vec<Issue>,
    line: usize,
    col: usize,
    width: (usize, usize),
    indents: &mut Vec<(usize, usize)>,
    expect_block: bool,
) {
    const MIXED: &str = "Indentation mixes tabs and spaces inconsistently";
    let top = indents.last().copied().unwrap_or((0, 0));
    if expect_block && width.0 <= top.0 {
        push(out, line, col, true, "Expected an indented block");
    }
    if width.0 > top.0 {
        if width.1 <= top.1 {
            push(out, line, col, true, MIXED);
        } else if !expect_block {
            push(out, line, col, true, "Unexpected indent");
        }
        indents.push(width);
        return;
    }
    while indents.last().is_some_and(|l| width.0 < l.0) {
        indents.pop();
    }
    let level = indents.last().copied().unwrap_or((0, 0));
    if width.0 != level.0 {
        push(out, line, col, true, "Indentation matches no outer block");
        indents.push(width);
    } else if width.1 != level.1 {
        push(out, line, col, true, MIXED);
    }
}

fn partner(close: char) -> char {
    match close {
        ')' => '(',
        ']' => '[',
        _ => '{',
    }
}

fn close_bracket(
    out: &mut Vec<Issue>,
    open: &mut Vec<(char, usize, usize)>,
    close: char,
    line: usize,
    col: usize,
) {
    let Some(at) = open.iter().rposition(|b| b.0 == partner(close)) else {
        push(
            out,
            line,
            col,
            true,
            format!("`{close}` has no opening bracket"),
        );
        return;
    };
    // Anything opened after the partner was left open.
    for (b, l, c) in open.drain(at..).skip(1) {
        push(out, l, c, true, format!("`{b}` is never closed"));
    }
}

// --- shell --------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq)]
enum Frame {
    Paren,
    CmdSub,
    /// `(( … ))`, a command.
    Arith,
    /// `$(( … ))`, part of a word.
    ArithSub,
    /// `name=( … )`: its elements are words, never keywords.
    Array,
    Brace,
    Param,
    DQuote,
    Backtick,
}

impl Frame {
    fn opener(self) -> &'static str {
        match self {
            Frame::Paren | Frame::Array => "`(`",
            Frame::CmdSub => "`$(`",
            Frame::Arith => "`((`",
            Frame::ArithSub => "`$((`",
            Frame::Brace => "`{`",
            Frame::Param => "`${`",
            Frame::DQuote => "Quote \"",
            Frame::Backtick => "Backquote",
        }
    }
}

struct Heredoc {
    end: String,
    strip_tabs: bool,
    line: usize,
    col: usize,
}

struct Case {
    /// Stack depth of the `case`: a bare `)` at that depth ends a pattern.
    depth: usize,
    /// A pattern comes next, so `done)` or `if|fi)` are not keywords.
    pattern: bool,
    line: usize,
    col: usize,
}

/// An `if` waiting for `fi`, or a `do` waiting for `done`.
struct Block {
    is_loop: bool,
    line: usize,
    col: usize,
}

#[derive(Default)]
struct Shell {
    stack: Vec<(Frame, usize, usize)>,
    /// Inside `'…'` (`false`) or `$'…'` (`true`), with the opening position.
    single: Option<(bool, usize, usize)>,
    heredocs: std::collections::VecDeque<Heredoc>,
    in_heredoc: bool,
    cases: Vec<Case>,
    blocks: Vec<Block>,
    /// An open `[` test (line, column, stack depth), and an open `[[`.
    test: Option<(usize, usize, usize)>,
    dtest: Option<(usize, usize)>,
    command_start: bool,
    word_start: bool,
    after_for: bool,
}

fn ends_word(c: Option<&char>) -> bool {
    c.map_or(true, |c| " \t;&|()<>".contains(*c))
}

impl Shell {
    fn run(mut self, text: &str, out: &mut Vec<Issue>) {
        self.command_start = true;
        self.word_start = true;
        let mut crlf = false;
        // First indented line decides: tabs or spaces.
        let mut indent_char = None;
        let mut mixed_reported = false;

        for (n, raw) in text.split('\n').enumerate() {
            let line = raw.strip_suffix('\r').unwrap_or(raw);
            if line.len() < raw.len() && !crlf {
                crlf = true;
                let col = line.chars().count();
                push(
                    out,
                    n,
                    col,
                    true,
                    "Windows line endings (CRLF) break shell scripts",
                );
            }

            if self.in_heredoc {
                if let Some(h) = self.heredocs.front() {
                    let body = if h.strip_tabs {
                        line.trim_start_matches('\t')
                    } else {
                        line
                    };
                    if body == h.end {
                        self.heredocs.pop_front();
                        self.in_heredoc = !self.heredocs.is_empty();
                    }
                }
                continue;
            }

            if self.single.is_none() && !self.in_quoted() {
                let lead: String = line
                    .chars()
                    .take_while(|c| matches!(c, ' ' | '\t'))
                    .collect();
                if let Some(first) = lead.chars().next().filter(|_| lead.len() < line.len()) {
                    let expected = *indent_char.get_or_insert(first);
                    if !mixed_reported && lead.chars().any(|c| c != expected) {
                        mixed_reported = true;
                        push(out, n, 0, false, "Indentation mixes tabs and spaces");
                    }
                }
            }

            let continued = self.line(n, line, out);

            if self.single.is_none() && !self.in_quoted() {
                // `\ ` at the end has its own, more useful, message.
                if !line.trim_end_matches([' ', '\t']).ends_with('\\') {
                    trailing_space(out, n, line);
                }
                if !continued {
                    self.unclosed_test(out);
                    self.command_start = true;
                    self.in_heredoc = !self.heredocs.is_empty();
                }
                self.word_start = true;
            }
        }

        if let Some((ansi, l, c)) = self.single {
            let q = if ansi { "$'" } else { "'" };
            push(out, l, c, true, format!("Quote {q} is never closed"));
        }
        for h in &self.heredocs {
            let message = format!("Heredoc has no closing `{}` line", h.end);
            push(out, h.line, h.col, true, message);
        }
        for (frame, l, c) in &self.stack {
            push(
                out,
                *l,
                *c,
                true,
                format!("{} is never closed", frame.opener()),
            );
        }
        for b in &self.blocks {
            let message = if b.is_loop {
                "`do` has no matching `done`"
            } else {
                "`if` has no matching `fi`"
            };
            push(out, b.line, b.col, true, message);
        }
        for case in &self.cases {
            push(
                out,
                case.line,
                case.col,
                true,
                "`case` has no matching `esac`",
            );
        }
        if let Some((l, c)) = self.dtest {
            push(out, l, c, true, "`[[` has no matching `]]`");
        }
    }

    /// A command ended: a `[` opened at this nesting level needed its `]` by
    /// now. Operators inside a `$(…)` within the test don't count.
    fn unclosed_test(&mut self, out: &mut Vec<Issue>) {
        if let Some((l, c, depth)) = self.test {
            if depth == self.stack.len() {
                self.test = None;
                push(out, l, c, true, "`[` has no matching ` ]`");
            }
        }
    }

    fn in_quoted(&self) -> bool {
        matches!(self.stack.last(), Some((Frame::DQuote, ..)))
    }

    /// Scan one line; `true` if it ends in a continuation `\`.
    fn line(&mut self, n: usize, line: &str, out: &mut Vec<Issue>) -> bool {
        let c: Vec<char> = line.chars().collect();
        let at = |i: usize| c.get(i).copied().unwrap_or('\0');
        let mut i = 0;
        while i < c.len() {
            let ch = c[i];

            if let Some((ansi, ..)) = self.single {
                if ansi && ch == '\\' {
                    i += 1;
                } else if ch == '\'' {
                    self.single = None;
                }
                i += 1;
                continue;
            }

            let top = self.stack.last().map(|f| f.0);
            let quoted = matches!(top, Some(Frame::DQuote | Frame::Param));

            if ch == '\\' {
                if i + 1 == c.len() {
                    return true;
                }
                if !quoted && c[i + 1..].iter().all(|c| matches!(c, ' ' | '\t')) {
                    push(
                        out,
                        n,
                        i,
                        false,
                        "Space after `\\` stops the line continuing",
                    );
                }
                i += 2;
                self.word_start = false;
                self.command_start = false;
                continue;
            }

            // Expansions, which work both in code and inside double quotes.
            if ch == '$' && at(i + 1) == '(' {
                if at(i + 2) == '(' {
                    self.stack.push((Frame::ArithSub, n, i));
                    i += 3;
                } else {
                    self.stack.push((Frame::CmdSub, n, i));
                    self.command_start = true;
                    self.word_start = true;
                    i += 2;
                }
                continue;
            }
            if ch == '$' && at(i + 1) == '{' {
                self.stack.push((Frame::Param, n, i));
                i += 2;
                continue;
            }
            if ch == '$' && matches!(at(i + 1), '#' | '$') {
                self.word_start = false;
                i += 2;
                continue;
            }
            if ch == '`' {
                if top == Some(Frame::Backtick) {
                    self.stack.pop();
                    self.word_start = false;
                } else {
                    self.stack.push((Frame::Backtick, n, i));
                    self.command_start = true;
                    self.word_start = true;
                }
                i += 1;
                continue;
            }

            if quoted {
                let in_param = top == Some(Frame::Param);
                // `'` is an ordinary character in `"…"` and `"${x:-it's}"`.
                let below = self.stack.iter().rev().nth(1).map(|f| f.0);
                match ch {
                    '"' if in_param => self.stack.push((Frame::DQuote, n, i)),
                    '"' => {
                        self.stack.pop();
                        self.word_start = false;
                    }
                    '\'' if in_param && below != Some(Frame::DQuote) => {
                        self.single = Some((false, n, i));
                    }
                    '}' if in_param => {
                        self.stack.pop();
                        self.word_start = false;
                    }
                    _ => {}
                }
                i += 1;
                continue;
            }

            // Plain code from here on.
            if ch == ' ' || ch == '\t' {
                self.word_start = true;
                i += 1;
                continue;
            }
            let in_arith = matches!(top, Some(Frame::Arith | Frame::ArithSub));
            if ch == '#' && self.word_start && !in_arith {
                break;
            }
            let arithmetic = self
                .stack
                .iter()
                .any(|f| matches!(f.0, Frame::Arith | Frame::ArithSub));
            let command = self.command_start;
            let word = self.word_start;
            self.command_start = false;
            self.word_start = false;

            match ch {
                '\'' => self.single = Some((false, n, i)),
                '$' if at(i + 1) == '\'' => {
                    self.single = Some((true, n, i));
                    i += 1;
                }
                '"' => self.stack.push((Frame::DQuote, n, i)),
                '(' if at(i + 1) == '(' && (command || self.after_for) => {
                    self.stack.push((Frame::Arith, n, i));
                    self.after_for = false;
                    i += 1;
                }
                '(' if i > 0 && c[i - 1] == '=' => {
                    self.stack.push((Frame::Array, n, i));
                    self.word_start = true;
                }
                '(' => {
                    self.stack.push((Frame::Paren, n, i));
                    self.command_start = true;
                    self.word_start = true;
                }
                ')' => {
                    self.word_start = true;
                    let depth = self.stack.len();
                    if let Some(case) = self.cases.last_mut().filter(|c| c.depth == depth) {
                        // End of a `case` pattern.
                        case.pattern = false;
                        self.command_start = true;
                    } else if in_arith && at(i + 1) == ')' {
                        // `for ((…)) do` and `((…)) then` need no `;`.
                        self.command_start = top == Some(Frame::Arith);
                        self.stack.pop();
                        i += 1;
                    } else if in_arith {
                        // Not arithmetic after all, but `((cmd) | cmd)`: the
                        // inner group closes here, the outer one stays open.
                        if let Some(frame) = self.stack.last_mut() {
                            frame.0 = if frame.0 == Frame::Arith {
                                Frame::Paren
                            } else {
                                Frame::CmdSub
                            };
                        }
                    } else if matches!(top, Some(Frame::Paren | Frame::CmdSub | Frame::Array)) {
                        self.stack.pop();
                        let depth = self.stack.len();
                        match self.cases.last_mut() {
                            // The `(pattern)` spelling.
                            Some(case) if case.depth == depth && case.pattern => {
                                case.pattern = false;
                                self.command_start = true;
                            }
                            // `if (cmd) then`
                            _ => self.command_start = top == Some(Frame::Paren),
                        }
                    } else {
                        self.close(&[Frame::Paren, Frame::CmdSub], ")", n, i, out);
                    }
                }
                '{' => {
                    self.stack.push((Frame::Brace, n, i));
                    self.command_start = true;
                }
                '}' => {
                    self.close(&[Frame::Brace], "}", n, i, out);
                    // `{ …; } then`, but not the `}` of a `{}` argument.
                    self.command_start = word;
                }
                '<' if at(i + 1) == '<' && !arithmetic => {
                    self.word_start = true;
                    if at(i + 2) == '<' {
                        i += 2;
                    } else {
                        i = self.heredoc(&c, n, i) - 1;
                    }
                }
                '<' | '>' => self.word_start = true,
                ';' | '&' | '|' => {
                    self.unclosed_test(out);
                    // `;;` and `;&` bring up the next `case` pattern.
                    if ch == ';' && matches!(at(i + 1), ';' | '&') {
                        if let Some(case) = self.cases.last_mut() {
                            case.pattern = true;
                        }
                        i += 1;
                    }
                    self.command_start = true;
                    self.word_start = true;
                }
                '[' if word && at(i + 1) == '[' && ends_word(c.get(i + 2)) => {
                    self.dtest = Some((n, i));
                    i += 1;
                }
                '[' if command && ends_word(c.get(i + 1)) => {
                    self.test = Some((n, i, self.stack.len()));
                }
                '[' if command && self.cases.is_empty() && matches!(at(i + 1), '-' | '$' | '"') => {
                    push(out, n, i, true, "Put a space after `[`");
                }
                ']' if self.dtest.is_some() && at(i + 1) == ']' && ends_word(c.get(i + 2)) => {
                    self.dtest = None;
                    // `if [[ … ]] then`
                    self.command_start = true;
                    i += 1;
                }
                ']' if word
                    && ends_word(c.get(i + 1))
                    && self.test.is_some_and(|t| t.2 == self.stack.len()) =>
                {
                    self.test = None;
                }
                // The variable in `for x do …`, where `do` needs no `;`.
                _ if self.after_for && word && (ch.is_ascii_alphabetic() || ch == '_') => {
                    self.after_for = false;
                    let mut end = i + 1;
                    while at(end).is_ascii_alphanumeric() || at(end) == '_' {
                        end += 1;
                    }
                    let mut next = end;
                    while matches!(at(next), ' ' | '\t') {
                        next += 1;
                    }
                    self.command_start =
                        at(next) == 'd' && at(next + 1) == 'o' && ends_word(c.get(next + 2));
                    i = end - 1;
                }
                _ if command && (ch.is_ascii_alphabetic() || ch == '_' || ch == '!') => {
                    let mut end = i + 1;
                    while at(end).is_ascii_alphanumeric() || at(end) == '_' {
                        end += 1;
                    }
                    if ends_word(c.get(end)) {
                        let name: String = c[i..end].iter().collect();
                        if !arithmetic && self.dtest.is_none() && top != Some(Frame::Array) {
                            self.keyword(&name, n, i, out);
                        }
                        let mut eq = end;
                        while matches!(at(eq), ' ' | '\t') {
                            eq += 1;
                        }
                        let spaced = eq > end && at(eq) == '=' && matches!(at(eq + 1), ' ' | '\0');
                        if spaced && !arithmetic && self.test.is_none() && self.dtest.is_none() {
                            push(out, n, end, false, "No spaces around `=` in an assignment");
                        }
                    }
                    i = end - 1;
                }
                _ => {}
            }
            i += 1;
        }
        false
    }

    /// A word in command position: the ones that open or close a block.
    fn keyword(&mut self, word: &str, line: usize, col: usize, out: &mut Vec<Issue>) {
        if word != "esac" && self.cases.last().is_some_and(|c| c.pattern) {
            return;
        }
        match word {
            "case" => self.cases.push(Case {
                depth: self.stack.len(),
                pattern: true,
                line,
                col,
            }),
            "esac" => {
                if self.cases.pop().is_none() {
                    push(out, line, col, true, "`esac` has no matching `case`");
                }
            }
            "for" | "select" => self.after_for = true,
            "if" | "do" => {
                self.blocks.push(Block {
                    is_loop: word == "do",
                    line,
                    col,
                });
                self.command_start = true;
            }
            "fi" => self.end_block(false, line, col, out),
            "done" => self.end_block(true, line, col, out),
            "then" | "elif" | "else" | "while" | "until" | "time" | "!" => {
                self.command_start = true;
            }
            _ => {}
        }
    }

    fn end_block(&mut self, is_loop: bool, line: usize, col: usize, out: &mut Vec<Issue>) {
        let Some(at) = self.blocks.iter().rposition(|b| b.is_loop == is_loop) else {
            let message = if is_loop {
                "`done` has no matching `do`"
            } else {
                "`fi` has no matching `if`"
            };
            push(out, line, col, true, message);
            return;
        };
        // Blocks opened after the partner were left open.
        for b in self.blocks.drain(at..).skip(1) {
            let message = if b.is_loop {
                "`do` has no matching `done`"
            } else {
                "`if` has no matching `fi`"
            };
            push(out, b.line, b.col, true, message);
        }
    }

    /// Read the delimiter after `<<` at `i`; returns where to carry on.
    fn heredoc(&mut self, c: &[char], n: usize, i: usize) -> usize {
        let mut j = i + 2;
        let strip_tabs = c.get(j) == Some(&'-');
        if strip_tabs {
            j += 1;
        }
        while matches!(c.get(j), Some(' ' | '\t')) {
            j += 1;
        }
        let mut end = String::new();
        let mut quote = None;
        while let Some(&ch) = c.get(j) {
            match quote {
                Some(q) if ch == q => quote = None,
                Some(_) => end.push(ch),
                None if ch == '\'' || ch == '"' => quote = Some(ch),
                None if ch == '\\' => {}
                None if ends_word(Some(&ch)) => break,
                None => end.push(ch),
            }
            j += 1;
        }
        if !end.is_empty() {
            self.heredocs.push_back(Heredoc {
                end,
                strip_tabs,
                line: n,
                col: i,
            });
        }
        j
    }

    /// A closer that doesn't match the innermost frame.
    fn close(&mut self, want: &[Frame], text: &str, n: usize, col: usize, out: &mut Vec<Issue>) {
        match self.stack.iter().rposition(|f| want.contains(&f.0)) {
            Some(at) => {
                for (frame, l, c) in self.stack.drain(at..).skip(1) {
                    push(
                        out,
                        l,
                        c,
                        true,
                        format!("{} is never closed", frame.opener()),
                    );
                }
            }
            None => push(
                out,
                n,
                col,
                true,
                format!("`{text}` has no opening bracket"),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn messages(lang: Lang, text: &str) -> Vec<(usize, String)> {
        check(lang, text)
            .into_iter()
            .map(|i| (i.line, i.message))
            .collect()
    }

    fn clean(lang: Lang, text: &str) {
        assert_eq!(messages(lang, text), vec![], "in: {text:?}");
    }

    fn one(lang: Lang, text: &str, line: usize, part: &str) {
        let found = messages(lang, text);
        assert_eq!(found.len(), 1, "in {text:?}: {found:?}");
        assert_eq!(found[0].0, line, "{found:?}");
        assert!(found[0].1.contains(part), "{found:?}");
    }

    #[test]
    fn valid_python_is_quiet() {
        clean(Lang::Python, "def f(a,\n      b):\n    return {a: b}\n");
        clean(Lang::Python, "x = '''\n  (not code\n'''\ny = \"#(\"  # )\n");
        clean(Lang::Python, "if x: y()\nclass A:\n\n# c\n    pass\n");
        clean(Lang::Python, "s = 'a \\\nb'\nt = 1 + \\\n    2\n");
        clean(Lang::Python, "def f():\n\tif x:\n\t\tpass\n\treturn\n");
        clean(
            Lang::Python,
            "x = f\"{a['b']}\"\nif a[1:]:  # why\n    pass\n",
        );
    }

    #[test]
    fn python_mistakes() {
        one(Lang::Python, "x = (1,\ny = 2\n", 0, "never closed");
        one(Lang::Python, "x = 1)\n", 0, "no opening");
        one(Lang::Python, "x = 'abc\ny = 1\n", 0, "not closed");
        one(Lang::Python, "\"\"\"doc\nx = 1\n", 0, "never closed");
        one(Lang::Python, "if x:\ny = 1\n", 1, "indented block");
        one(Lang::Python, "x = 1\n  y = 2\n", 1, "Unexpected indent");
        one(Lang::Python, "if x:\n    a\n  b\n", 2, "no outer block");
        one(
            Lang::Python,
            "if x:\n        a\n\tb\n",
            2,
            "tabs and spaces",
        );
        one(Lang::Python, "x = 1 \n", 0, "Trailing");
        one(Lang::Python, "def f():\n", 0, "indented block");
    }

    #[test]
    fn valid_shell_is_quiet() {
        clean(
            Lang::Shell,
            "#!/bin/bash\necho \"${#a[@]} $# ${x#*/}\" # it's (\n",
        );
        clean(
            Lang::Shell,
            "case $1 in\n  a|b) echo ;;\n  *) exit 1 ;;\nesac\n",
        );
        clean(Lang::Shell, "x=$(case $1 in a) echo 1;; esac)\n");
        clean(Lang::Shell, "cat <<-'EOF'\n\tit's ( \n\tEOF\necho ok\n");
        clean(Lang::Shell, "cat <<A <<B\n'\nA\n\"\nB\n");
        clean(
            Lang::Shell,
            "if [ -f x ] && [[ $y =~ ^(a|b)$ ]]; then\n  :\nfi\n",
        );
        clean(
            Lang::Shell,
            "for ((i=0; i<3; i++)); do echo $((1<<i)); done\n",
        );
        clean(
            Lang::Shell,
            "echo 'multi\nline (' \"and\nmore [\" $'it\\'s'\n",
        );
        clean(Lang::Shell, "[ x$(a || true) = \"$(b | c)\" ] && return\n");
        clean(Lang::Shell, "((a; b) 2>&1 |\n  c)\n");
        clean(
            Lang::Shell,
            "f() {\n  find . -exec rm {} \\;\n}\narr=(a\n b) # )\n",
        );
        clean(Lang::Shell, "echo \"$(echo \")\")\" `date` <<< \"x\"\n");
        clean(
            Lang::Shell,
            "echo \"it's ${x:-it's}\" ${y:-'}'}\n[ -n \"$a\" \\\n  ]\n",
        );
    }

    #[test]
    fn shell_mistakes() {
        one(Lang::Shell, "echo 'abc\n", 0, "never closed");
        one(Lang::Shell, "echo \"abc\n", 0, "never closed");
        one(Lang::Shell, "x=$(ls\n", 0, "never closed");
        one(Lang::Shell, "f() {\n  :\n", 0, "never closed");
        one(Lang::Shell, "echo hi)\n", 0, "no opening");
        one(Lang::Shell, "cat <<EOF\nhi\n", 0, "no closing");
        one(Lang::Shell, "if [ -f x; then :; fi\n", 0, "no matching");
        one(Lang::Shell, "if [-f x ]; then :; fi\n", 0, "space after");
        one(Lang::Shell, "name = value\n", 0, "No spaces");
        one(Lang::Shell, "a \\ \nb\n", 0, "continuing");
    }

    #[test]
    fn valid_shell_blocks_are_quiet() {
        clean(Lang::Shell, "if a; then b; elif c; then d; else e; fi\n");
        clean(
            Lang::Shell,
            "while read x; do echo done fi; done < f | cat\n",
        );
        clean(
            Lang::Shell,
            "for ((;;)) do :; done\nif [[ a ]] then :; fi\n",
        );
        clean(Lang::Shell, "for file do :; done\nfor i\ndo :; done\n");
        clean(Lang::Shell, "if (a) then :; fi\nif { a; } then :; fi\n");
        clean(
            Lang::Shell,
            "case $1 in\n do) ;;\n done|fi) ;;\n (if) x ;;\nesac\n",
        );
        clean(
            Lang::Shell,
            "a=(if do\n done)\necho {} done $((1)) fi $(x) done\n",
        );
        clean(Lang::Shell, "done=1; fi_x; echo \\\n done # fi\n");
    }

    #[test]
    fn shell_block_mistakes() {
        one(Lang::Shell, "if a; then\n  b\n", 0, "matching `fi`");
        one(Lang::Shell, "for x in 1; do\n  b\n", 0, "matching `done`");
        one(Lang::Shell, "a\nfi\n", 1, "matching `if`");
        one(Lang::Shell, "while a; done\n", 0, "matching `do`");
        one(
            Lang::Shell,
            "for x; do\n if a; then\n done\n",
            1,
            "matching `fi`",
        );
        one(Lang::Shell, "case $1 in\n a) ;;\n", 0, "matching `esac`");
    }

    #[test]
    fn detects_by_name_or_shebang() {
        let d = |p: &str, l: &str| detect(Path::new(p), l);
        assert_eq!(d("a.py", ""), Some(Lang::Python));
        assert_eq!(d("run", "#!/usr/bin/env python3"), Some(Lang::Python));
        assert_eq!(d("run", "#!/bin/sh"), Some(Lang::Shell));
        assert_eq!(d("a.txt", "hello"), None);
    }
}
