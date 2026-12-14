//! The app's log: where its lines about the watch and about copies go. By
//! default each line goes to stderr; a test can start the app with a log
//! that collects the lines instead.

use std::sync::{Arc, Mutex};

/// Where log lines go. Clones write to the same place.
#[derive(Clone, Debug, Default)]
pub struct Log {
    /// The lines kept, when the log collects them; `None` for stderr.
    collected: Option<Arc<Mutex<Vec<String>>>>,
}

impl Log {
    /// Writes each line to stderr.
    pub fn stderr() -> Log {
        Log::default()
    }

    /// Keeps each line, for [`Log::lines`].
    pub fn collecting() -> Log {
        Log {
            collected: Some(Arc::default()),
        }
    }

    /// Writes one line, such as `gmm: no watch found`.
    pub fn line(&self, line: impl Into<String>) {
        let line = line.into();
        match &self.collected {
            Some(lines) => lines.lock().unwrap().push(line),
            None => stderr_line(&line),
        }
    }

    /// The lines collected so far, in order; none for a log to stderr.
    pub fn lines(&self) -> Vec<String> {
        self.collected
            .as_ref()
            .map(|lines| lines.lock().unwrap().clone())
            .unwrap_or_default()
    }
}

/// Writes `line` to stderr, after the UTC time (`2026-12-14T09:39:19Z
/// gmm: ...`); without the time under systemd, whose journal adds its own
/// (it sets `JOURNAL_STREAM`).
pub fn stderr_line(line: &str) {
    if std::env::var_os("JOURNAL_STREAM").is_some() {
        eprintln!("{line}");
    } else {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        eprintln!("{} {line}", stamp(now));
    }
}

/// `secs` after 1970-01-01 UTC as `YYYY-MM-DDTHH:MM:SSZ`.
pub fn stamp(secs: u64) -> String {
    let days = (secs / 86_400) as i64;
    let rest = secs % 86_400;
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        rest / 3600,
        rest / 60 % 60,
        rest % 60
    )
}

/// The date `days` after 1970-01-01 (Howard Hinnant's civil_from_days).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stamp_is_the_utc_time_in_iso_form_also_on_a_leap_day_and_at_the_year_end() {
        assert_eq!(stamp(0), "1970-01-01T00:00:00Z");
        // 2024-02-29 12:34:56 UTC, a leap day.
        assert_eq!(stamp(1_709_210_096), "2024-02-29T12:34:56Z");
        assert_eq!(stamp(1_709_251_200), "2024-03-01T00:00:00Z");
        // 2000 is a leap year (divisible by 400).
        assert_eq!(stamp(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(stamp(1_735_689_599), "2024-12-31T23:59:59Z");
        assert_eq!(stamp(1_797_241_559), "2026-12-14T09:45:59Z");
    }
}
