//! The lines of a log as the window keeps them: limited, coloured and filtered.

use std::{collections::VecDeque, ops::Range};

use engine::{Ended, LogLine};
use gpui_kit::SharedString;
use time::OffsetDateTime;

/// The oldest lines go when there are more.
pub const MOST: usize = 50_000;
/// Or when they are longer than this together: 50,000 of the longest would be 800 MB.
const MOST_BYTES: usize = 64 << 20;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub at: Option<OffsetDateTime>,
    /// Without ANSI codes.
    pub text: SharedString,
    /// In order, and never over each other.
    pub looks: Vec<(Range<usize>, Look)>,
    pub cut: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Entry {
    Line(Line),
    Ended(Ended),
}

impl Entry {
    fn bytes(&self) -> usize {
        match self {
            Self::Line(line) => line.text.len() + size_of_val(line.looks.as_slice()),
            Self::Ended(_) => 0,
        }
    }
}

/// How ANSI codes ask for text to look.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Look {
    pub ink: Option<Ink>,
    pub bold: bool,
    pub dim: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Gray,
    Red,
    Green,
    Yellow,
    Blue,
    Magenta,
    Cyan,
    Rgb(u32),
}

/// How the shown lines changed: some went at the start, and some came at the end.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Change {
    pub dropped: usize,
    pub added: usize,
}

#[derive(Debug, Default)]
pub struct Book {
    entries: VecDeque<Entry>,
    bytes: usize,
    /// How many entries were dropped so far. An entry's number is its index plus this, so it stays
    /// the same.
    dropped: usize,
    /// In lower case. Empty shows everything.
    filter: String,
    /// The numbers of the entries that the filter lets through.
    shown: VecDeque<usize>,
}

impl Book {
    pub fn push(&mut self, new: impl IntoIterator<Item = Entry>) -> Change {
        let mut change = Change::default();
        for entry in new {
            self.bytes += entry.bytes();
            while self.entries.len() == MOST || self.bytes > MOST_BYTES {
                let Some(oldest) = self.entries.pop_front() else {
                    break;
                };
                self.bytes -= oldest.bytes();
                if self.shown.front() == Some(&self.dropped) {
                    self.shown.pop_front();
                    change.dropped += 1;
                }
                self.dropped += 1;
            }
            if passes(&entry, &self.filter) {
                self.shown.push_back(self.dropped + self.entries.len());
                change.added += 1;
            }
            self.entries.push_back(entry);
        }
        // More than fits at once: some came and went without being seen.
        let unseen = change.added.saturating_sub(self.shown.len());
        change.added -= unseen;
        change.dropped -= unseen.min(change.dropped);
        change
    }

    pub fn set_filter(&mut self, filter: &str) {
        self.filter = filter.trim().to_lowercase();
        self.shown = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, entry)| passes(entry, &self.filter))
            .map(|(index, _)| index + self.dropped)
            .collect();
    }

    #[must_use]
    pub fn filter(&self) -> &str {
        &self.filter
    }

    /// How many entries are shown.
    #[must_use]
    pub fn len(&self) -> usize {
        self.shown.len()
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.shown.is_empty()
    }

    /// How many entries there are, shown or not.
    #[must_use]
    pub fn total(&self) -> usize {
        self.entries.len()
    }

    /// An entry by its place in the shown ones, with its number.
    #[must_use]
    pub fn get(&self, index: usize) -> Option<(usize, &Entry)> {
        let number = *self.shown.get(index)?;
        let entry = self.entries.get(number.checked_sub(self.dropped)?)?;
        Some((number, entry))
    }

    /// The shown lines between two numbers, for the clipboard.
    #[must_use]
    pub fn text(&self, numbers: Range<usize>) -> String {
        let from = self.shown.partition_point(|number| *number < numbers.start);
        let lines = (from..self.shown.len())
            .map_while(|index| self.get(index).filter(|(number, _)| *number < numbers.end));
        lines.fold(String::new(), |mut text, (_, entry)| {
            if let Entry::Line(line) = entry {
                text.push_str(&line.text);
                text.push('\n');
            }
            text
        })
    }

    /// Where the filter matches in a line.
    #[must_use]
    pub fn matches(&self, line: &Line) -> Vec<Range<usize>> {
        matches(&line.text, &self.filter)
    }
}

fn passes(entry: &Entry, filter: &str) -> bool {
    match entry {
        _ if filter.is_empty() => true,
        Entry::Line(line) if line.text.is_ascii() => {
            line.text.to_ascii_lowercase().contains(filter)
        }
        Entry::Line(line) => !matches(&line.text, filter).is_empty(),
        Entry::Ended(_) => false,
    }
}

fn matches(text: &str, filter: &str) -> Vec<Range<usize>> {
    if filter.is_empty() {
        return vec![];
    }
    // Lower case can be longer or shorter, so remember where each byte came from.
    let mut lower = String::with_capacity(text.len());
    let mut from = Vec::with_capacity(text.len() + 1);
    for (index, letter) in text.char_indices() {
        for small in letter.to_lowercase() {
            lower.push(small);
            from.resize(lower.len(), index);
        }
    }
    from.push(text.len());
    let found = lower.match_indices(filter).map(|(start, part)| {
        let last = from[start + part.len() - 1];
        let end = text[last..]
            .chars()
            .next()
            .map_or(last, |letter| last + letter.len_utf8());
        from[start]..end
    });
    found.collect()
}

impl From<LogLine> for Line {
    fn from(line: LogLine) -> Self {
        // A progress bar goes back to the start of its line. Its last state counts.
        let raw = line.text.trim_end_matches('\r');
        let raw = raw.rsplit('\r').next().unwrap_or(raw);
        let (text, looks) = plain(raw);
        Self {
            at: line.at,
            text: text.into(),
            looks,
            cut: line.cut,
        }
    }
}

/// Splits text from its ANSI codes. Only colour, bold and dim are kept.
fn plain(raw: &str) -> (String, Vec<(Range<usize>, Look)>) {
    let mut text = String::with_capacity(raw.len());
    let mut looks: Vec<(Range<usize>, Look)> = Vec::new();
    let mut look = Look::default();
    let mut from = 0;
    let mut letters = raw.chars().peekable();
    while let Some(letter) = letters.next() {
        match letter {
            '\u{1b}' => match letters.next() {
                Some('[') => {
                    let mut codes = String::new();
                    // Ends with a letter or a sign such as `~`.
                    let end = letters.by_ref().find(|c| {
                        let end = ('\u{40}'..='\u{7e}').contains(c);
                        if !end {
                            codes.push(*c);
                        }
                        end
                    });
                    if end == Some('m') {
                        if look != Look::default() && from < text.len() {
                            looks.push((from..text.len(), look));
                        }
                        from = text.len();
                        look.apply(&codes);
                    }
                }
                // A title or a link, up to its end sign.
                Some(']') => {
                    while let Some(c) = letters.next() {
                        if c == '\u{7}' || (c == '\u{1b}' && letters.next_if_eq(&'\\').is_some()) {
                            break;
                        }
                    }
                }
                _ => {}
            },
            '\t' => text.push_str("    "),
            letter if letter.is_control() => {}
            letter => text.push(letter),
        }
    }
    if look != Look::default() && from < text.len() {
        looks.push((from..text.len(), look));
    }
    (text, looks)
}

impl Look {
    fn apply(&mut self, codes: &str) {
        let mut codes = codes
            .split([';', ':'])
            .map(|code| code.parse::<u32>().unwrap_or(0));
        while let Some(code) = codes.next() {
            match code {
                0 => *self = Self::default(),
                1 => self.bold = true,
                2 => self.dim = true,
                22 => (self.bold, self.dim) = (false, false),
                30..=37 => self.ink = basic(code - 30),
                90..=97 => self.ink = basic(code - 90),
                39 => self.ink = None,
                38 | 48 => {
                    let ink = match codes.next() {
                        Some(5) => codes.next().and_then(indexed),
                        Some(2) => {
                            let mut part = || codes.next().unwrap_or(0).min(255);
                            Some(Ink::Rgb(part() << 16 | part() << 8 | part()))
                        }
                        _ => None,
                    };
                    if code == 38 {
                        self.ink = ink;
                    }
                }
                _ => {}
            }
        }
    }
}

/// Black and white are left to the theme, or one of them could not be read.
fn basic(code: u32) -> Option<Ink> {
    match code {
        0 => Some(Ink::Gray),
        1 => Some(Ink::Red),
        2 => Some(Ink::Green),
        3 => Some(Ink::Yellow),
        4 => Some(Ink::Blue),
        5 => Some(Ink::Magenta),
        6 => Some(Ink::Cyan),
        _ => None,
    }
}

/// One of the 256 colours of a terminal.
fn indexed(code: u32) -> Option<Ink> {
    match code {
        0..16 => basic(code % 8),
        16..232 => {
            let code = code - 16;
            let part = |part: u32| if part == 0 { 0 } else { 55 + part * 40 };
            let (red, green, blue) = (code / 36, code / 6 % 6, code % 6);
            Some(Ink::Rgb(part(red) << 16 | part(green) << 8 | part(blue)))
        }
        232..256 => Some(Ink::Gray),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use engine::LogStream;

    use super::*;

    fn line(text: &str) -> Entry {
        Entry::Line(Line::from(LogLine {
            stream: LogStream::Stdout,
            at: None,
            text: text.into(),
            cut: false,
        }))
    }

    fn shown(book: &Book) -> Vec<String> {
        let entries = (0..book.len()).filter_map(|index| book.get(index));
        entries
            .map(|(_, entry)| match entry {
                Entry::Line(line) => line.text.to_string(),
                Entry::Ended(_) => "ended".into(),
            })
            .collect()
    }

    #[test]
    fn reads_ansi_codes() {
        let (text, looks) =
            plain("a \u{1b}[1;31mred\u{1b}[0m \u{1b}[38;5;196mx\u{1b}[39my\u{1b}[2Kz");
        assert_eq!(text, "a red xyz");
        let red = Look {
            ink: Some(Ink::Red),
            bold: true,
            dim: false,
        };
        let exact = Look {
            ink: Some(Ink::Rgb(0xff_0000)),
            ..Look::default()
        };
        assert_eq!(looks, [(2..5, red), (6..7, exact)]);

        let link = "\u{1b}]8;;http://a\u{1b}\\text\u{1b}]8;;\u{7}!\u{1b}[31";
        assert_eq!(plain(link).0, "text!");
        let Entry::Line(progress) = line("10%\r50%\r100%\r") else {
            panic!()
        };
        assert_eq!(progress.text, "100%");
    }

    #[test]
    fn filters_without_regard_to_case() {
        let mut book = Book::default();
        book.push(["An Error", "fine", "ERRORS, error", "ŻÓŁW error"].map(line));
        book.set_filter(" error ");
        assert_eq!(shown(&book), ["An Error", "ERRORS, error", "ŻÓŁW error"]);
        let change = book.push([line("ok"), line("error 5")]);
        assert_eq!(
            change,
            Change {
                dropped: 0,
                added: 1
            }
        );
        assert_eq!(matches("ERRORS, error", "error"), [0..5, 8..13]);
        assert_eq!(matches("ŻÓŁW x", "żółw").first(), Some(&(0.."ŻÓŁW".len())));
        assert_eq!(book.text(0..3), "An Error\nERRORS, error\n");
        book.set_filter("");
        assert_eq!(book.len(), 6);
    }

    #[test]
    fn long_lines_leave_sooner() {
        let mut book = Book::default();
        let long = "x".repeat(1 << 20);
        book.push((0..70).map(|_| line(&long)));
        assert_eq!((book.len(), book.total()), (64, 64));
        let change = book.push([line("short")]);
        assert_eq!(
            change,
            Change {
                dropped: 1,
                added: 1
            }
        );
    }

    #[test]
    fn keeps_the_last_lines() {
        let mut book = Book::default();
        book.push((0..MOST).map(|n| line(&n.to_string())));
        let (number, _) = book.get(5).unwrap();
        let change = book.push(["a", "b", "c"].map(line));
        assert_eq!(
            change,
            Change {
                dropped: 3,
                added: 3
            }
        );
        assert_eq!((book.len(), book.total()), (MOST, MOST));
        assert_eq!(book.get(2).unwrap().0, number, "a line keeps its number");
        assert_eq!(book.text(number..number + 1), "5\n");

        let change = book.push((0..MOST + 10).map(|n| line(&n.to_string())));
        assert_eq!(
            change,
            Change {
                dropped: MOST,
                added: MOST
            }
        );
        assert_eq!(book.len(), MOST);
    }
}
