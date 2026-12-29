//! Comparing version numbers as winget does: part by part between the dots, the number in
//! each part first and what follows it after.

use std::cmp::Ordering;

pub fn newer(a: &str, b: &str) -> bool {
    compare(a, b) == Ordering::Greater
}

pub fn compare(a: &str, b: &str) -> Ordering {
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let none = Part::default();
        let o = a.get(i).unwrap_or(&none).cmp(b.get(i).unwrap_or(&none));
        if o != Ordering::Equal {
            return o;
        }
    }
    Ordering::Equal
}

#[derive(Default, PartialEq, Eq)]
struct Part {
    number: u64,
    rest: String,
}

impl Ord for Part {
    fn cmp(&self, other: &Self) -> Ordering {
        self.number.cmp(&other.number).then_with(|| {
            // `1.0-beta` comes before `1.0`.
            match (self.rest.is_empty(), other.rest.is_empty()) {
                (true, true) => Ordering::Equal,
                (true, false) => Ordering::Greater,
                (false, true) => Ordering::Less,
                (false, false) => self.rest.cmp(&other.rest),
            }
        })
    }
}

impl PartialOrd for Part {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

fn parts(v: &str) -> Vec<Part> {
    let v = v.trim();
    // `v1.2` is `1.2`.
    let v = match v.strip_prefix(['v', 'V']) {
        Some(r) if r.starts_with(|c: char| c.is_ascii_digit()) => r,
        _ => v,
    };
    // What comes after `+` says how it was built, not which version it is.
    let v = v.split('+').next().unwrap_or(v);
    v.split('.')
        .map(|p| {
            let p = p.trim();
            let end = p.find(|c: char| !c.is_ascii_digit()).unwrap_or(p.len());
            Part {
                number: if end == 0 {
                    0
                } else {
                    p[..end].parse().unwrap_or(u64::MAX)
                },
                rest: p[end..].to_ascii_lowercase(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        for (older, newer_one) in [
            ("1.9", "1.10"),
            ("26.05", "26.06"),
            ("1.0", "1.0.1"),
            ("1.0-beta", "1.0"),
            ("1.0-alpha", "1.0-beta"),
            ("v2.3", "2.4"),
            ("8.9.9", "8.9.9.1"),
            ("26.02-v1.5.7-R2", "26.05-v1.5.7-R1"),
        ] {
            assert!(newer(newer_one, older), "{newer_one} > {older}");
            assert!(!newer(older, newer_one), "{older} < {newer_one}");
        }
    }

    #[test]
    fn the_same_version_written_differently_is_not_newer() {
        for (a, b) in [("1.0", "1.0.0"), ("26.06", "26.6.0"), ("v1.2", "1.2")] {
            assert_eq!(compare(a, b), Ordering::Equal, "{a} = {b}");
        }
    }
}
