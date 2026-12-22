use std::{collections::VecDeque, time::Duration};

use time::{OffsetDateTime, format_description::well_known::Rfc3339};

/// Longer lines are cut, so that one line cannot fill the screen or memory.
const MAX_LINE: usize = 16 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LogRequest {
    /// The most lines to return, counted from the end.
    pub tail: usize,
    /// Only lines written in this last stretch of time.
    pub since: Option<Duration>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Logs {
    pub lines: Vec<LogLine>,
    /// Older lines matched, and were left out because of `tail`.
    pub more: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogLine {
    pub stream: LogStream,
    pub at: Option<OffsetDateTime>,
    /// As written, so it may have ANSI codes.
    pub text: String,
    /// The end of a very long line was left out.
    pub cut: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogStream {
    /// Also everything from a container with a terminal, which has only one stream.
    Stdout,
    Stderr,
}

/// Joins the pieces Docker sends into lines, and keeps the last ones.
#[derive(Debug)]
pub(crate) struct LineBuffer {
    keep: usize,
    lines: VecDeque<LogLine>,
    more: bool,
    /// A line without its end yet, per stream.
    open: [Option<Partial>; 2],
}

#[derive(Debug, Default)]
struct Partial {
    at: Option<OffsetDateTime>,
    bytes: Vec<u8>,
    cut: bool,
}

impl LineBuffer {
    pub(crate) fn new(keep: usize) -> Self {
        Self {
            keep,
            lines: VecDeque::new(),
            more: false,
            open: [None, None],
        }
    }

    pub(crate) fn push(&mut self, stream: LogStream, piece: &[u8]) {
        let slot = match stream {
            LogStream::Stdout => 0,
            LogStream::Stderr => 1,
        };
        for part in piece.split_inclusive(|byte| *byte == b'\n') {
            // Docker splits a long line, and puts a time before each piece of it.
            let (at, text) = split_time(part);
            let ended = text.last() == Some(&b'\n');
            let text = text.strip_suffix(b"\n").unwrap_or(text);
            let text = text.strip_suffix(b"\r").filter(|_| ended).unwrap_or(text);

            let mut line = self.open[slot].take().unwrap_or_else(|| Partial {
                at,
                ..Partial::default()
            });
            let room = MAX_LINE - line.bytes.len();
            line.cut |= text.len() > room;
            line.bytes.extend_from_slice(&text[..text.len().min(room)]);
            if ended {
                self.finish(stream, &line);
            } else {
                self.open[slot] = Some(line);
            }
        }
    }

    fn finish(&mut self, stream: LogStream, line: &Partial) {
        self.lines.push_back(LogLine {
            stream,
            at: line.at,
            text: String::from_utf8_lossy(&line.bytes).into_owned(),
            cut: line.cut,
        });
        if self.lines.len() > self.keep {
            self.lines.pop_front();
            self.more = true;
        }
    }

    /// Whole lines so far.
    pub(crate) fn len(&self) -> usize {
        self.lines.len()
    }

    /// Whole lines so far. A line without its end waits for the rest.
    pub(crate) fn take_lines(&mut self) -> Vec<LogLine> {
        std::mem::take(&mut self.lines).into()
    }

    pub(crate) fn into_logs(mut self) -> Logs {
        let open = std::mem::take(&mut self.open);
        for (stream, line) in [LogStream::Stdout, LogStream::Stderr].into_iter().zip(open) {
            if let Some(line) = line {
                self.finish(stream, &line);
            }
        }
        Logs {
            lines: self.lines.into(),
            more: self.more,
        }
    }
}

fn split_time(piece: &[u8]) -> (Option<OffsetDateTime>, &[u8]) {
    let Some(space) = piece.iter().take(40).position(|byte| *byte == b' ') else {
        return (None, piece);
    };
    let time = str::from_utf8(&piece[..space])
        .ok()
        .and_then(|text| OffsetDateTime::parse(text, &Rfc3339).ok());
    time.map_or((None, piece), |at| (Some(at), &piece[space + 1..]))
}

#[cfg(test)]
mod tests {
    use super::*;

    const TIME: &str = "2026-01-01T10:00:00.123456789Z ";

    #[test]
    fn joins_the_pieces_of_a_long_line() {
        let mut buffer = LineBuffer::new(10);
        buffer.push(LogStream::Stdout, format!("{TIME}one ").as_bytes());
        buffer.push(LogStream::Stderr, format!("{TIME}other\n").as_bytes());
        buffer.push(LogStream::Stdout, format!("{TIME}two\r\n").as_bytes());
        let logs = buffer.into_logs();
        let texts: Vec<_> = logs.lines.iter().map(|line| line.text.as_str()).collect();
        assert_eq!(texts, ["other", "one two"]);
        assert!(logs.lines.iter().all(|line| line.at.is_some()));
    }

    #[test]
    fn keeps_the_last_lines_and_says_so() {
        let mut buffer = LineBuffer::new(2);
        buffer.push(LogStream::Stdout, b"1\n2\n");
        buffer.push(LogStream::Stdout, b"no line end");
        let logs = buffer.into_logs();
        assert!(logs.more);
        assert_eq!(logs.lines[1].text, "no line end");
        assert_eq!(logs.lines.len(), 2);
    }

    #[test]
    fn cuts_a_very_long_line_only() {
        let mut buffer = LineBuffer::new(9);
        for length in [MAX_LINE, MAX_LINE + 1] {
            buffer.push(LogStream::Stdout, &vec![b'x'; length]);
            buffer.push(LogStream::Stdout, b"\n");
        }
        let lines = buffer.into_logs().lines;
        assert_eq!((lines[0].cut, lines[1].cut), (false, true));
        assert_eq!(lines[1].text.len(), MAX_LINE);
    }
}
