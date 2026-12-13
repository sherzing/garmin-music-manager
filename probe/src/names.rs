//! The name guard. The probe only ever creates files named
//! `gmm-probe-<YYYYMMDD>-<HHMMSS>-<tag>.<ext>` (and one folder kind, `gmm-probe-<stamp>-<tag>`,
//! for `playlist-test`) and only ever deletes objects whose name passes
//! [`is_probe_name`]. Uploads take a [`ProbeName`], which can only be built here, so no other
//! name can reach the watch.

use std::fmt;

pub const PREFIX: &str = "gmm-probe-";

/// A file name the probe is allowed to create. Built only by [`ProbeName::new`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProbeName(String);

impl ProbeName {
    /// `tag` is restricted to `[A-Za-z0-9-]` and `ext` to `[a-z0-9]`, so the name stays plain ASCII.
    pub fn new(stamp: &str, tag: &str, ext: &str) -> Self {
        check_stamp_and_tag(stamp, tag);
        assert!(
            !ext.is_empty()
                && ext
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()),
            "ext must be [a-z0-9]+"
        );
        let name = format!("{PREFIX}{stamp}-{tag}.{ext}");
        debug_assert!(is_probe_name(&name));
        ProbeName(name)
    }

    /// A folder name: `gmm-probe-<stamp>-<tag>`, same rules, no extension.
    pub fn folder(stamp: &str, tag: &str) -> Self {
        check_stamp_and_tag(stamp, tag);
        let name = format!("{PREFIX}{stamp}-{tag}");
        debug_assert!(is_probe_name(&name));
        ProbeName(name)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

fn check_stamp_and_tag(stamp: &str, tag: &str) {
    assert!(is_stamp(stamp), "stamp must be YYYYMMDD-HHMMSS");
    assert!(
        !tag.is_empty() && tag.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
        "tag must be [A-Za-z0-9-]+"
    );
}

impl fmt::Display for ProbeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The current local time as `YYYYMMDD-HHMMSS`.
pub fn stamp_now() -> String {
    chrono::Local::now().format("%Y%m%d-%H%M%S").to_string()
}

pub fn is_stamp(s: &str) -> bool {
    is_stamp_bytes(s.as_bytes())
}

fn is_stamp_bytes(b: &[u8]) -> bool {
    b.len() == 15
        && b[..8].iter().all(u8::is_ascii_digit)
        && b[8] == b'-'
        && b[9..].iter().all(u8::is_ascii_digit)
}

/// True only for names the probe could have created: `gmm-probe-` followed by a
/// `YYYYMMDD-HHMMSS` timestamp. Everything else on the watch is off limits for deletion.
pub fn is_probe_name(name: &str) -> bool {
    match name.strip_prefix(PREFIX) {
        // Bytes, not str slicing: a non-ASCII name must be refused, not panic.
        Some(rest) => {
            let b = rest.as_bytes();
            b.len() > 15 && is_stamp_bytes(&b[..15]) && b[15] == b'-'
        }
        None => false,
    }
}

/// True when `name` belongs to the run with `stamp`: it starts with exactly
/// `gmm-probe-<stamp>-`. False for an invalid stamp.
pub fn matches_stamp(name: &str, stamp: &str) -> bool {
    is_stamp(stamp)
        && name
            .strip_prefix(PREFIX)
            .and_then(|rest| rest.strip_prefix(stamp))
            .is_some_and(|rest| rest.starts_with('-') && rest.len() > 1)
}

/// The last path component of `path` (`Music/x.mp3` -> `x.mp3`).
pub fn leaf(path: &str) -> &str {
    path.trim_end_matches('/')
        .rsplit('/')
        .next()
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn built_names_pass_the_guard() {
        let n = ProbeName::new("20261207-101500", "write", "mp3");
        assert_eq!(n.as_str(), "gmm-probe-20261207-101500-write.mp3");
        assert!(is_probe_name(n.as_str()));
    }

    #[test]
    fn the_guard_refuses_everything_else() {
        for bad in [
            "song.mp3",
            "GarminDevice.xml",
            "gmm-probe.mp3",
            "gmm-probe-.mp3",
            "gmm-probe-x.mp3",
            "gmm-probe-2026120-101500-a.mp3",
            "gmm-probe-20261207-10150-a.mp3",
            "gmm-probe-20261207-101500.mp3",
            "GMM-PROBE-20261207-101500-a.mp3",
            " gmm-probe-20261207-101500-a.mp3",
            "Music",
            "",
            "gmm-probe-2026120\u{e9}-101500-a.mp3",
            "gmm-probe-\u{1f3b5}\u{1f3b5}\u{1f3b5}\u{1f3b5}-a.mp3",
        ] {
            assert!(!is_probe_name(bad), "{bad:?} must be refused");
        }
    }

    #[test]
    fn a_stamp_matches_only_its_own_run() {
        let st = "20261213-221045";
        for ours in [
            "gmm-probe-20261213-221045-pl",
            "gmm-probe-20261213-221045-pl-A.m3u8",
            "gmm-probe-20261213-221045-pl-D.pla",
            "gmm-probe-20261213-221045-pl2",
            "gmm-probe-20261213-221045-pl2-N.m3u8",
        ] {
            assert!(matches_stamp(ours, st), "{ours:?}");
        }
        for other in [
            "gmm-probe-20261213-225044-pl",
            "gmm-probe-20261213-2210450-pl",
            "gmm-probe-20261213-221045",
            "gmm-probe-20261213-221045.mp3",
            "gmm-probe-20261210-234017-cat-a-genre-podcast-in-music.mp3",
            "GMM-PROBE-20261213-221045-pl",
            "x-gmm-probe-20261213-221045-pl",
            "01 With Space.mp3",
            "04 Mot\u{f6}rhead \u{c7}a va.mp3",
            "05 A Very Long Track Name With Filler Words To See How The Watch Copes With Long File Names In Its Playlists Too, Ok.mp3",
            "",
        ] {
            assert!(!matches_stamp(other, st), "{other:?}");
        }
        // Not a stamp: matches nothing, not even names that start with it.
        assert!(!matches_stamp("gmm-probe-2026-x", "2026"));
        assert!(!matches_stamp("gmm-probe--x", ""));
    }

    #[test]
    fn leaf_takes_the_last_component() {
        assert_eq!(leaf("Music/gmm-probe-x.mp3"), "gmm-probe-x.mp3");
        assert_eq!(leaf("a.mp3"), "a.mp3");
    }

    #[test]
    fn a_folder_name_has_no_extension_and_passes_the_guard() {
        let n = ProbeName::folder("20261213-220000", "pl");
        assert_eq!(n.as_str(), "gmm-probe-20261213-220000-pl");
        assert!(is_probe_name(n.as_str()));
    }

    #[test]
    fn tags_may_carry_capital_letters() {
        let n = ProbeName::new("20261213-220000", "pl-A", "m3u8");
        assert_eq!(n.as_str(), "gmm-probe-20261213-220000-pl-A.m3u8");
    }

    #[test]
    #[should_panic]
    fn odd_folder_tags_cannot_be_built() {
        let _ = ProbeName::folder("20261213-220000", "pl/../x");
    }

    #[test]
    #[should_panic]
    fn odd_tags_cannot_be_built() {
        let _ = ProbeName::new("20261207-101500", "../Music", "mp3");
    }
}
