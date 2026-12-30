//! Which versions a report's own words say are affected, for reports nobody has yet put in
//! a form a program can read: `7-Zip before 26.03 contains …`.

use applib_types::version::compare;
use std::cmp::Ordering;

/// A text as words in lower case, without the marks around them; a `.` ends a sentence.
pub fn words(text: &str) -> Vec<String> {
    let mut all = Vec::new();
    for w in text.split_whitespace() {
        let word = w
            .trim_matches(|c: char| ",.;:()[]\"'`".contains(c))
            .to_lowercase();
        if !word.is_empty() {
            all.push(word);
        }
        if w.ends_with('.') {
            all.push(".".into());
        }
    }
    all
}

fn named(name: &str) -> Vec<String> {
    let mut all = words(name);
    all.retain(|w| w != ".");
    all
}

/// Where `name` stands among the words.
fn places(words: &[String], name: &[String]) -> Vec<usize> {
    if name.is_empty() {
        return Vec::new();
    }
    words
        .windows(name.len())
        .enumerate()
        .filter(|(_, w)| *w == name)
        .map(|(i, _)| i)
        .collect()
}

/// Whether the text is about the program: named at its start, or straight before a version.
pub fn about(text: &str, name: &str) -> bool {
    let (text, name) = (words(text), named(name));
    let near = bounds(&text, &name).iter().any(|b| b.near);
    near || places(&text, &name)
        .iter()
        .any(|p| *p <= 2 && !other(text.get(p + name.len()..).unwrap_or_default()))
}

/// What follows a name when it is not the program itself that is meant.
fn other(after: &[String]) -> bool {
    after.iter().take(3).any(|w| {
        matches!(
            w.as_str(),
            "plugin" | "extension" | "add-on" | "for" | "module"
        )
    })
}

struct Bound<'a> {
    from: Option<&'a str>,
    to: &'a str,
    /// `to` is affected as well.
    with: bool,
    /// The program's name stands right before.
    near: bool,
}

impl Bound<'_> {
    fn has(&self, version: &str) -> bool {
        let end = compare(version, self.to);
        self.from
            .is_none_or(|f| compare(version, f) != Ordering::Less)
            && (end == Ordering::Less || (self.with && end == Ordering::Equal))
    }
}

fn number(w: &str) -> bool {
    let w = w.strip_prefix('v').unwrap_or(w);
    w.starts_with(|c: char| c.is_ascii_digit()) && !w.contains(['-', '/'])
}

fn bounds<'a>(text: &'a [String], name: &[String]) -> Vec<Bound<'a>> {
    let named = places(text, name);
    let word = |i: usize| text.get(i).map(String::as_str).unwrap_or_default();
    // The version at `i`, or after a word such as "version" there.
    let at = |i: usize| -> Option<&'a str> {
        let i = i + usize::from(matches!(word(i), "version" | "versions" | "release"));
        text.get(i).map(String::as_str).filter(|w| number(w))
    };
    let mut all = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let (first, to, with) = match (word(i), word(i + 1)) {
            ("prior", "to") => (i, at(i + 2), false),
            ("before", _) | ("until", _) => (i, at(i + 1), false),
            ("through", _) => (i, at(i + 1), true),
            ("up", "to") if word(i + 2) == "and" => (i, at(i + 4), true),
            // "Up to 1.2 (excluding)" is rare; the wider reading misses nothing.
            ("up", "to") => (i, at(i + 2), true),
            (v, "and") if number(v) && matches!(word(i + 2), "prior" | "earlier" | "below") => {
                (i, Some(word(i)), true)
            }
            _ => (i, None, false),
        };
        if let Some(to) = to {
            // "From 8.9.7 until 8.9.8", or "8.9.7 through 8.9.8".
            let from = (first > 0 && number(word(first - 1))).then(|| text[first - 1].as_str());
            let start = first - usize::from(from.is_some());
            let near = named.iter().any(|p| {
                let end = p + name.len();
                end <= start && start - end <= 3 && {
                    let between = &text[end..start];
                    !other(between) && !between.iter().any(|w| w == ".")
                }
            });
            all.push(Bound {
                from,
                to,
                with,
                near,
            });
        }
        i += 1;
    }
    all
}

/// Whether the text says that the version is affected; nothing when it does not tell.
pub fn affected(text: &str, name: &str, version: &str) -> Option<bool> {
    let (text, name) = (words(text), named(name));
    let mut all = bounds(&text, &name);
    // Beside other programs, only what is said of this one counts.
    if all.iter().any(|b| b.near) {
        all.retain(|b| b.near);
    }
    if all.iter().any(|b| b.has(version)) {
        return Some(true);
    }
    // With several, one may be of a part or a branch, and none of them clears the version.
    (all.len() == 1).then_some(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_reports_say() {
        for (text, name, version, says) in [
            (
                "7-Zip before 26.03 contains an uninitialized",
                "7-Zip",
                "24.07",
                Some(true),
            ),
            (
                "7-Zip before 26.03 contains an uninitialized",
                "7-Zip",
                "26.03",
                Some(false),
            ),
            (
                "7-Zip before 26.03 contains an uninitialized",
                "7-Zip",
                "26.06",
                Some(false),
            ),
            (
                "7-Zip File Manager before 26.03 fails",
                "7-Zip",
                "26.02",
                Some(true),
            ),
            // The other programs' versions are not this one's.
            (
                "7-Zip before 21.02, p7zip 16.02, and p7zip-project p7zip through 27.06 contain",
                "7-Zip",
                "26.06",
                Some(false),
            ),
            (
                "Notepad++ is a free editor. Prior to 8.9.8, an attacker",
                "Notepad++",
                "8.8.1",
                Some(true),
            ),
            (
                "Notepad++ is a free editor. In versions 8.8.1 and prior, a",
                "Notepad++",
                "8.8.1",
                Some(true),
            ),
            (
                "Notepad++ is a free editor. In versions 8.8.1 and prior, a",
                "Notepad++",
                "8.8.2",
                Some(false),
            ),
            (
                "Notepad++ is a free editor. From 8.9.7 until 8.9.8, the",
                "Notepad++",
                "8.8.1",
                Some(false),
            ),
            (
                "Notepad++ is a free editor. From 8.9.7 until 8.9.8, the",
                "Notepad++",
                "8.9.7",
                Some(true),
            ),
            (
                "A flaw in WinMerge up to and including 2.16.40.",
                "WinMerge",
                "2.16.40",
                Some(true),
            ),
            // Two branches: the first does not clear a version of the second.
            (
                "Tool is free. Prior to 1.4.2 and before 2.0.1 it",
                "Tool",
                "2.5",
                None,
            ),
            (
                "Tool is free. Prior to 1.4.2 and before 2.0.1 it",
                "Tool",
                "2.0.0",
                Some(true),
            ),
            (
                "An overflow in 7-Zip lets attackers run code.",
                "7-Zip",
                "26.06",
                None,
            ),
        ] {
            assert_eq!(affected(text, name, version), says, "{version}: {text}");
        }
    }

    #[test]
    fn a_report_about_something_else_is_told_apart() {
        assert!(about("7-Zip before 26.03 contains", "7-Zip"));
        assert!(about(
            "An issue was found in WinMerge up to 2.16.",
            "WinMerge"
        ));
        assert!(about("The VLC media player crashes", "VLC media player"));
        assert!(!about("The WinMerge plugin for Jenkins leaks", "WinMerge"));
        assert!(!about("Backup software that calls 7-Zip unsafely", "7-Zip"));
        assert!(!about("p7zip 16.02 has an overflow", "7-Zip"));
    }
}
