//! Times as people say them.

use std::sync::OnceLock;

use time::{Duration, OffsetDateTime, UtcOffset};

static HERE: OnceLock<UtcOffset> = OnceLock::new();

/// Finds the time zone. Only possible before the program has a second thread.
pub fn find_time_zone() {
    HERE.get_or_init(|| UtcOffset::current_local_offset().unwrap_or(UtcOffset::UTC));
}

/// For example `14:03:59`, on this Mac's clock.
#[must_use]
pub(crate) fn clock(at: OffsetDateTime) -> String {
    let (hour, minute, second) = at
        .to_offset(HERE.get().copied().unwrap_or(UtcOffset::UTC))
        .to_hms();
    format!("{hour:02}:{minute:02}:{second:02}")
}

/// For example `3 h`. One unit is enough to know how old something is.
#[must_use]
pub(crate) fn length(length: Duration) -> String {
    let seconds = length.whole_seconds().max(0);
    match seconds {
        0..60 => format!("{seconds} s"),
        60..3_600 => format!("{} min", seconds / 60),
        3_600..86_400 => format!("{} h", seconds / 3_600),
        _ => format!("{} d", seconds / 86_400),
    }
}

#[must_use]
pub(crate) fn since(at: OffsetDateTime) -> String {
    length(OffsetDateTime::now_utc() - at)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn uses_one_unit() {
        let text = |seconds| length(Duration::seconds(seconds));
        assert_eq!(
            text(-5),
            "0 s",
            "the clocks of the VM and the Mac can differ"
        );
        assert_eq!(text(59), "59 s");
        assert_eq!(text(60), "1 min");
        assert_eq!(text(7_300), "2 h");
        assert_eq!(text(200_000), "2 d");
    }
}
