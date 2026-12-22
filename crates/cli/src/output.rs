use std::{
    env,
    io::{self, ErrorKind, IsTerminal, Write},
    process::ExitCode,
};

use serde::Serialize;

use crate::failure::Failure;

/// Raised when a field is removed or changes its meaning.
const VERSION: u32 = 1;

/// The only place that writes to stdout.
#[derive(Debug)]
pub(crate) struct Output {
    json: bool,
    terminal: bool,
    color: bool,
}

#[derive(Serialize)]
struct Envelope<'a, T> {
    version: u32,
    profile: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    data: Option<&'a T>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<&'a Failure>,
}

/// A result that can also be shown as text.
pub(crate) trait Text: Serialize {
    fn text(&self, style: &Style) -> String;
}

/// How text may look.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Style {
    pub(crate) terminal: bool,
    color: bool,
}

impl Style {
    pub(crate) fn paint(&self, color: Color, text: &str) -> String {
        if !self.color || color == Color::None {
            return text.to_owned();
        }
        let code = match color {
            Color::None => 0,
            Color::Good => 32,
            Color::Warn => 33,
            Color::Bad => 31,
        };
        format!("\x1b[{code}m{text}\x1b[0m")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Color {
    None,
    Good,
    Warn,
    Bad,
}

impl Output {
    pub(crate) fn new(json: bool) -> Self {
        let terminal = io::stdout().is_terminal();
        let no_color = env::var_os("NO_COLOR").is_some_and(|value| !value.is_empty());
        Self {
            json,
            terminal,
            color: terminal && !no_color,
        }
    }

    /// Whether a person is there to answer a question.
    pub(crate) fn can_ask(&self) -> bool {
        !self.json && self.terminal && io::stdin().is_terminal() && io::stderr().is_terminal()
    }

    /// Asks a yes or no question. Anything but yes is a no.
    pub(crate) fn ask(&self, about: &impl Text, question: &str) -> io::Result<bool> {
        let answer = self.ask_text(about, &format!("{question} [y/N] "))?;
        Ok(matches!(answer.to_lowercase().as_str(), "y" | "yes"))
    }

    pub(crate) fn ask_text(&self, about: &impl Text, question: &str) -> io::Result<String> {
        let text = about.text(&self.style());
        write(&mut io::stderr().lock(), &format!("{text}{question}"))?;
        let mut answer = String::new();
        io::stdin().read_line(&mut answer)?;
        Ok(answer.trim().to_owned())
    }

    fn style(&self) -> Style {
        Style {
            terminal: self.terminal,
            color: self.color,
        }
    }

    /// A result that also failed, in part or as a whole.
    pub(crate) fn failed_result(
        &self,
        profile: Option<&str>,
        data: &impl Text,
        error: &Failure,
    ) -> io::Result<ExitCode> {
        if self.json {
            let envelope = Envelope {
                version: VERSION,
                profile,
                data: Some(data),
                error: Some(error),
            };
            write(&mut io::stdout().lock(), &self::envelope(&envelope)?)?;
            return Ok(ExitCode::from(error.exit));
        }
        write(&mut io::stdout().lock(), &data.text(&self.style()))?;
        self.failure(profile, error)
    }

    pub(crate) fn result(&self, profile: Option<&str>, data: &impl Text) -> io::Result<ExitCode> {
        let text = if self.json {
            envelope(&Envelope {
                version: VERSION,
                profile,
                data: Some(data),
                error: None,
            })?
        } else {
            data.text(&self.style())
        };
        write(&mut io::stdout().lock(), &text)?;
        Ok(ExitCode::SUCCESS)
    }

    /// JSON goes to stdout, so that a script finds the answer in one place.
    pub(crate) fn failure(&self, profile: Option<&str>, error: &Failure) -> io::Result<ExitCode> {
        if self.json {
            let envelope = Envelope::<()> {
                version: VERSION,
                profile,
                data: None,
                error: Some(error),
            };
            write(&mut io::stdout().lock(), &self::envelope(&envelope)?)?;
        } else {
            let mut text = format!("Error: {}\n", error.message);
            for (label, value) in [("Cause", &error.cause), ("Fix", &error.fix)] {
                if let Some(value) = value {
                    text.push_str(&format!("{label}: {value}\n"));
                }
            }
            write(&mut io::stderr().lock(), &text)?;
        }
        Ok(ExitCode::from(error.exit))
    }
}

fn envelope<T: Serialize>(envelope: &Envelope<'_, T>) -> io::Result<String> {
    Ok(serde_json::to_string(envelope)? + "\n")
}

fn write(target: &mut impl Write, text: &str) -> io::Result<()> {
    target.write_all(text.as_bytes())?;
    target.flush()
}

/// `colimactl ps | head -1` closes the pipe early, which is not a failure.
pub(crate) fn write_failed(error: &io::Error) -> ExitCode {
    if error.kind() == ErrorKind::BrokenPipe {
        ExitCode::SUCCESS
    } else {
        ExitCode::FAILURE
    }
}

/// Columns padded to the same width. The last one is not padded.
pub(crate) fn table(style: &Style, head: &[&str], rows: &[Vec<(Color, String)>]) -> String {
    let width = |column: usize| {
        let cells = rows
            .iter()
            .filter_map(|row| row.get(column))
            .map(|(_, text)| text.chars().count());
        cells.chain([head[column].len()]).max().unwrap_or(0)
    };
    let widths: Vec<usize> = (0..head.len()).map(width).collect();
    let line = |cells: Vec<(Color, &str)>| {
        let last = cells.len().saturating_sub(1);
        let mut line = String::new();
        for (column, (color, text)) in cells.into_iter().enumerate() {
            line.push_str(&style.paint(color, text));
            if column < last {
                let pad = widths[column].saturating_sub(text.chars().count()) + 2;
                line.extend(std::iter::repeat_n(' ', pad));
            }
        }
        line.truncate(line.trim_end().len());
        line + "\n"
    };
    let mut text = line(head.iter().map(|title| (Color::None, *title)).collect());
    for row in rows {
        text.push_str(&line(
            row.iter()
                .map(|(color, text)| (*color, text.as_str()))
                .collect(),
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn color_does_not_change_the_columns() {
        let rows = vec![
            vec![(Color::Bad, "looping".into()), (Color::None, "a".into())],
            vec![(Color::Good, "ok".into()), (Color::None, String::new())],
        ];
        let plain = table(
            &Style {
                terminal: false,
                color: false,
            },
            &["STATUS", "NAME"],
            &rows,
        );
        assert_eq!(plain, "STATUS   NAME\nlooping  a\nok\n");
        let painted = table(
            &Style {
                terminal: true,
                color: true,
            },
            &["STATUS", "NAME"],
            &rows,
        );
        assert!(painted.contains("\x1b[31mlooping\x1b[0m  a"));
        assert_eq!(
            anstream::adapter::strip_str(&painted)
                .to_string()
                .lines()
                .nth(1),
            Some("looping  a")
        );
    }
}
