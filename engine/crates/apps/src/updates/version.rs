//! 只对有序版本比较。未知格式交给来源复核，不按字符串排序。
use std::cmp::Ordering;

#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
struct Version {
    core: Vec<u64>,
    phase: i8,
    serial: u64,
    revision: u64,
}

fn parse(raw: &str) -> Option<Version> {
    let s = raw.trim().trim_start_matches('v');
    if s.is_empty() || s.len() > 96 || !s.is_ascii() {
        return None;
    }
    let s = s.split('+').next()?;
    let (s, revision) = match s.rsplit_once('_') {
        Some((version, rev)) => (version, rev.parse().ok()?),
        None => (s, 0),
    };
    let i = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (digits, suffix) = s.split_at(i);
    let mut core: Vec<u64> = digits
        .trim_end_matches(['-', '.'])
        .split(['.', '-'])
        .map(str::parse)
        .collect::<Result<_, _>>()
        .ok()?;
    while core.len() > 1 && core.last() == Some(&0) {
        core.pop();
    }
    let suffix = suffix.to_ascii_lowercase();
    let stage = suffix.trim_end_matches(|c: char| c.is_ascii_digit() || c == '.' || c == '-');
    let phase = match stage {
        "dev" => -4,
        "a" | "alpha" => -3,
        "b" | "beta" => -2,
        "rc" | "pre" => -1,
        "" => 0,
        "post" => 1,
        _ => return None,
    };
    let n = suffix.get(stage.len()..)?.trim_start_matches(['.', '-']);
    let serial = if n.is_empty() { 0 } else { n.parse().ok()? };
    Some(Version {
        core,
        phase,
        serial,
        revision,
    })
}

pub(crate) fn compare(a: &str, b: &str) -> Option<Ordering> {
    Some(parse(a)?.cmp(&parse(b)?))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compare_release_channels_revisions_and_unknowns() {
        for (a, b) in [
            ("2.9", "2.10"),
            ("3.2", "3.2_1"),
            ("2.5.24_1", "2.5.24_2"),
            ("v1.0.0-rc.3", "1.0"),
            ("1.2.3-rc.9", "1.2.3-rc.10"),
            ("26.4.1", "26.7.5"),
            ("2.9.0.post0", "3.0"),
        ] {
            assert_eq!(compare(a, b), Some(Ordering::Less), "{a} {b}");
        }
        assert_eq!(compare("1.0.0", "1"), Some(Ordering::Equal));
        assert_eq!(compare("latest", "3"), None);
        assert_eq!(compare("3.6.3", "3.5.10"), Some(Ordering::Greater));
    }
}
