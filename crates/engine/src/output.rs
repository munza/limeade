//! What Colima says while it works. Without a terminal, its lines look like
//! `time="…" level=info msg="starting ..." context=vm`, and Lima's come in between.

use crate::{EngineError, ErrorCode, profile::Step};

#[derive(Debug, Default, PartialEq, Eq)]
struct Line {
    level: String,
    message: String,
    /// The part of Colima that speaks, such as `vm` or `docker`.
    context: String,
}

impl Line {
    fn read(line: &str) -> Option<Self> {
        let mut found = Self::default();
        let mut rest = line.trim();
        while let Some((key, after)) = rest.split_once('=') {
            let (value, next) = value(after)?;
            match key.trim() {
                "level" => found.level = value,
                "msg" => found.message = value,
                "context" => found.context = value,
                _ => {}
            }
            rest = next;
        }
        (!found.level.is_empty()).then_some(found)
    }
}

/// The value at the start, and what comes after it. Quoted ones are written as Go strings.
fn value(text: &str) -> Option<(String, &str)> {
    let Some(quoted) = text.strip_prefix('"') else {
        let (value, rest) = text.split_once(' ').unwrap_or((text, ""));
        return Some((value.to_owned(), rest));
    };
    let mut value = String::new();
    let mut letters = quoted.char_indices();
    while let Some((index, letter)) = letters.next() {
        match letter {
            '"' => return Some((value, &quoted[index + 1..])),
            '\\' => match letters.next()?.1 {
                'n' => value.push('\n'),
                't' => value.push('\t'),
                other => value.push(other),
            },
            letter => value.push(letter),
        }
    }
    None
}

/// The text of a warning.
pub(crate) fn warning(line: &str) -> Option<String> {
    let line = Line::read(line)?;
    (line.level == "warning").then_some(line.message)
}

/// Without the codes for colour and for moving about.
pub(crate) fn plain(line: &str) -> String {
    let mut plain = String::with_capacity(line.len());
    let mut letters = line.chars();
    while let Some(letter) = letters.next() {
        if letter != '\x1b' {
            plain.push(letter);
        } else if letters.next() == Some('[') {
            // The first letter ends it.
            letters.find(|c| ('@'..='~').contains(c));
        }
    }
    plain
}

/// The step that starts with this line. Other lines, also of newer versions, start none.
pub(crate) fn step(line: &str) -> Option<Step> {
    let line = Line::read(line)?;
    let message = line.message.trim_end_matches(['.', ' ']);
    match (line.context.as_str(), message) {
        ("", "done") => Some(Step::Connect),
        ("", message) if message.starts_with("starting") => Some(Step::Settings),
        ("", message) if message.starts_with("stopping") => Some(Step::Stop),
        ("", message) if message.starts_with("deleting") => Some(Step::Delete),
        ("vm", "creating and starting" | "starting") => Some(Step::Machine),
        ("docker", "provisioning") => Some(Step::Docker),
        _ => None,
    }
}

/// The message of the last `fatal` or `error` line, or else the last line.
pub(crate) fn last_error(log: &str) -> Option<String> {
    let worst = log.lines().rev().filter_map(Line::read);
    worst
        .into_iter()
        .find(|line| matches!(line.level.as_str(), "fatal" | "error"))
        .map(|line| line.message)
        .or_else(|| {
            let last = log.lines().rfind(|line| !line.trim().is_empty())?;
            Some(last.trim().to_owned())
        })
}

/// A failure that is known by its text, with what to do about it.
pub(crate) fn known_failure(what: &str, log: &str) -> Option<EngineError> {
    let has = |texts: &[&str]| texts.iter().any(|text| log.contains(text));
    let error = |code, cause: &str, fix: &str| {
        Some(EngineError::new(code, what).cause(cause).fix(fix).raw(log))
    };
    if has(&["in use by instance"]) {
        return error(
            ErrorCode::DiskLocked,
            "Its disk is still marked as in use, as after a crash",
            "Force it to stop, then start it again",
        );
    }
    if let Some(runtime) = log
        .split_once("runtime disk provisioned for ")
        .and_then(|(_, rest)| rest.split_whitespace().next())
    {
        return error(
            ErrorCode::WrongRuntime,
            &format!("Its disk was set up for {runtime}, and cannot be used for another runtime"),
            "Start it with the runtime it had, or delete the profile with its data",
        );
    }
    if has(&["no space left on device"]) {
        return error(
            ErrorCode::NoSpace,
            "The Mac's disk is full",
            "Free some space, then try again",
        );
    }
    let missing = |tool: &str| {
        let line = |line: &str| line.contains(tool) && line.contains("not found");
        log.lines().any(line)
    };
    if missing("lima") {
        return error(
            ErrorCode::LimaMissing,
            "Lima, which Colima needs, is missing",
            "Run `brew install lima`",
        );
    }
    if missing("docker") {
        return error(
            ErrorCode::ToolMissing,
            "The `docker` command, which Colima needs, is missing",
            "Run `brew install docker`",
        );
    }
    if has(&[
        "no such host",
        "ould not resolve host",
        "network is unreachable",
        "network is down",
        "TLS handshake timeout",
    ]) {
        return error(
            ErrorCode::NoNetwork,
            "There was no connection to the internet to download Linux",
            "Check the connection, then try again",
        );
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_steps_of_a_start() {
        let log = r#"time="2026-12-23T01:00:00+01:00" level=info msg="starting colima [profile=a]"
time="2026-12-23T01:00:00+01:00" level=info msg="runtime: docker"
time="2026-12-23T01:00:01+01:00" level=info msg="starting ..." context=vm
time="2026-12-23T01:00:01+01:00" level=info msg="Waiting for the essential requirement 1 of 4: \"ssh\""
time="2026-12-23T01:00:09+01:00" level=info msg="provisioning ..." context=docker
time="2026-12-23T01:00:09+01:00" level=info msg="starting ..." context=docker
plain text = with "quotes
time="2026-12-23T01:00:12+01:00" level=info msg=done"#;
        let steps: Vec<_> = log.lines().filter_map(step).collect();
        let expected = [Step::Settings, Step::Machine, Step::Docker, Step::Connect];
        assert_eq!(steps, expected);
        let first = r#"level=info msg="creating and starting ..." context=vm"#;
        assert_eq!(step(first), Some(Step::Machine));
    }

    #[test]
    fn reads_the_message_of_the_last_error() {
        let log = "time=\"x\" level=warning msg=\"a\"\ntime=\"x\" level=fatal msg=\"say \\\"hi\\\"\" context=vm\nend\n";
        assert_eq!(last_error(log).as_deref(), Some("say \"hi\""));
        assert_eq!(last_error("plain text\n\n").as_deref(), Some("plain text"));
        assert_eq!(last_error(""), None);
    }

    #[test]
    fn explains_known_failures() {
        let cases = [
            (
                "level=fatal msg=\"failed to run attach disk \\\"colima\\\", in use by instance \\\"colima\\\"\"",
                Some(ErrorCode::DiskLocked),
            ),
            (
                "level=fatal msg=\"runtime disk provisioned for containerd runtime. Delete container data\"",
                Some(ErrorCode::WrongRuntime),
            ),
            (
                "write /x: no space left on device",
                Some(ErrorCode::NoSpace),
            ),
            (
                "dial tcp: lookup github.com: no such host",
                Some(ErrorCode::NoNetwork),
            ),
            (
                "limactl not found, run 'brew install lima'",
                Some(ErrorCode::LimaMissing),
            ),
            (
                "docker not found, run 'brew install docker'",
                Some(ErrorCode::ToolMissing),
            ),
            (
                "exec: \"docker\": executable file not found in $PATH",
                Some(ErrorCode::ToolMissing),
            ),
            ("level=fatal msg=\"exit status 1\"", None),
        ];
        for (log, code) in cases {
            assert_eq!(
                known_failure("x", log).map(|error| error.code),
                code,
                "{log}"
            );
        }
    }
}
