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
        .any(|p| *p <= 2 && !borrowed(&text, *p) && !other(&text[p + name.len()..]))
}

/// Whether the text is said of the program, and not of something named together with it:
/// `PHAR OpenSSL signature bypass` is about PHP.
pub fn subject(text: &str, name: &str, publisher: &str) -> bool {
    let (text, name, by) = (words(text), named(name), named(publisher));
    places(&text, &name).into_iter().any(|p| {
        let first = p == 0 || {
            let w = &text[p - 1];
            matches!(w.as_str(), "." | "the" | "a" | "an" | "in" | "of")
                || number(w)
                || by.contains(w)
        };
        first && !borrowed(&text, p) && !other(&text[p + name.len()..])
    })
}

/// Whether the name at `p` only tells what another program is made for or uses:
/// `QAT Engine for OpenSSL`, `rust-openssl provides OpenSSL bindings`.
fn borrowed(text: &[String], p: usize) -> bool {
    let word = |back: usize| p.checked_sub(back).map_or("", |i| text[i].as_str());
    match word(1) {
        "provides" | "uses" | "using" | "via" | "calls" => true,
        "for" => matches!(
            word(2),
            "engine"
                | "plugin"
                | "extension"
                | "add-on"
                | "module"
                | "provider"
                | "bindings"
                | "wrapper"
                | "connector"
                | "integration"
        ),
        _ => false,
    }
}

/// What follows a name when it is not the program itself that is meant.
fn other(after: &[String]) -> bool {
    after.iter().take(3).any(|w| {
        matches!(
            w.as_str(),
            "plugin" | "extension" | "add-on" | "for" | "module" | "bindings" | "wrapper"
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
    /// And not as in `the installer for 7-Zip before 26`, which may have versions of its own.
    clear: bool,
    /// Another name stands right before: `the bundled Scintilla before 5.6.1`.
    others: bool,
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

/// Whether what is said from `start` on is said of something named right before it, and not
/// of what the text is about.
fn of_another(text: &[String], start: usize) -> bool {
    let before = text[..start].iter().rev().map(String::as_str).find(|w| {
        !matches!(
            *w,
            "version" | "versions" | "release" | "releases" | "in" | "from" | "all" | "and"
        )
    });
    before.is_some_and(|w| {
        !matches!(
            w,
            "." | "affects"
                | "affected"
                | "affecting"
                | "impacts"
                | "impacted"
                | "vulnerable"
                | "vulnerability"
                | "vulnerabilities"
                | "issue"
                | "flaw"
                | "bug"
                | "exists"
                | "present"
                | "found"
                | "discovered"
                | "is"
                | "are"
                | "was"
                | "it"
        )
    })
}

/// Whether the number before is an amount: `writes up to 7 bytes`.
fn unit(w: &str) -> bool {
    matches!(
        w,
        "bit"
            | "bits"
            | "byte"
            | "bytes"
            | "kb"
            | "mb"
            | "gb"
            | "characters"
            | "times"
            | "seconds"
            | "minutes"
            | "hours"
            | "days"
            | "percent"
    )
}

fn bounds<'a>(text: &'a [String], name: &[String]) -> Vec<Bound<'a>> {
    let named = places(text, name);
    let word = |i: usize| text.get(i).map(String::as_str).unwrap_or_default();
    // The version at `i`, or after a word such as "version" there.
    let at = |i: usize| -> Option<&'a str> {
        let i = i + usize::from(matches!(word(i), "version" | "versions" | "release"));
        text.get(i)
            .map(String::as_str)
            .filter(|w| number(w) && !unit(word(i + 1)))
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
            // "From 8.9.7 until 8.9.8", "8.9.7 through 8.9.8" or "8.9.7 to before 8.9.8".
            let back = match first {
                1.. if number(word(first - 1)) => 1,
                2.. if word(first - 1) == "to" && number(word(first - 2)) => 2,
                _ => 0,
            };
            let start = first - back;
            let from = (back > 0).then(|| text[start].as_str());
            let close = |p: &usize| {
                let end = p + name.len();
                !borrowed(text, *p) && end <= start && start - end <= 3 && {
                    let between = &text[end..start];
                    !other(between) && !between.iter().any(|w| w == ".")
                }
            };
            let near = named.iter().any(close);
            let clear = |p: &usize| close(p) && (*p == 0 || text[p - 1] != "for");
            all.push(Bound {
                from,
                to,
                with,
                near,
                clear: named.iter().any(clear),
                others: !near && of_another(text, start),
            });
        }
        i += 1;
    }
    all
}

/// Whether the versions said to be affected are surely the program's own, when
/// [`affected`] says that this one is. `subject`: the text is about the program.
pub fn surely(text: &str, name: &str, version: &str, subject: bool) -> bool {
    let (text, name) = (words(text), named(name));
    bounds(&text, &name)
        .iter()
        .any(|b| b.has(version) && (b.clear || (subject && !b.near && !b.others)))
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
    // Nor does what is said of something else, such as a library in the program.
    (all.len() == 1 && !all[0].others).then_some(false)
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
    fn the_version_of_a_part_does_not_clear_the_program() {
        for (text, says) in [
            (
                "Notepad++ crashes because of the bundled Scintilla before 5.6.1",
                None,
            ),
            (
                "Notepad++ crashes. The flaw is in Scintilla versions prior to 5.6.1",
                None,
            ),
            (
                "Notepad++ crashes. The vulnerability exists in versions before 5.6.1",
                Some(false),
            ),
            (
                "Notepad++ crashes. This affects all versions before 5.6.1",
                Some(false),
            ),
        ] {
            assert_eq!(affected(text, "Notepad++", "8.9.8"), says, "{text}");
        }
    }

    #[test]
    fn an_amount_is_not_a_version_and_a_range_has_a_start() {
        let text = "rust-openssl provides OpenSSL bindings for Rust. From 0.10.0 to before 0.10.79, \
                    sizes are wrong. OpenSSL writes up to 7 bytes past the end.";
        assert!(!about(text, "OpenSSL"));
        assert_ne!(affected(text, "OpenSSL", "1.1.1w"), Some(true));
        let text = "Tool is free. From 2.0 to before 2.5, it fails";
        assert_eq!(affected(text, "Tool", "1.9"), Some(false));
        assert_eq!(affected(text, "Tool", "2.4"), Some(true));
        assert_eq!(affected(text, "Tool", "2.5"), Some(false));
    }

    #[test]
    fn what_is_said_of_another_program_is_not_sure() {
        let sure = |text: &str, name: &str, by: &str, version: &str| {
            assert_eq!(affected(text, name, version), Some(true), "{text}");
            surely(text, name, version, subject(text, name, by))
        };
        for text in [
            "PHAR OpenSSL signature bypass. In versions before 8.2.32, the",
            "The installer for OpenSSL before 1.6.1 loads a library",
            "OpenSSL is used. The bundled Tool before 1.6.1 fails",
        ] {
            assert!(!sure(text, "OpenSSL", "OpenSSL", "1.1.1w"), "{text}");
        }
        for text in [
            "OpenSSL before 3.0.1 fails",
            "Issue in the OpenSSL library. Prior to 3.0.1, it fails",
            "A flaw in OpenSSL allows a crash. This affects versions before 3.0.1",
        ] {
            assert!(sure(text, "OpenSSL", "OpenSSL", "1.1.1w"), "{text}");
        }
        let text = "Mozilla Firefox is a browser. Prior to 141, it fails";
        assert!(sure(text, "Firefox", "Mozilla", "140.0"));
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
        for text in [
            "Observable discrepancy in some Intel(R) QAT Engine for OpenSSL software before version v1.6.1",
            "rust-openssl provides OpenSSL bindings for Rust. From 0.10.0 to before 0.10.79",
        ] {
            assert!(!about(text, "OpenSSL"), "{text}");
        }
        assert!(about("The installer for 7-Zip before 26 loads", "7-Zip"));
        assert!(!about("p7zip 16.02 has an overflow", "7-Zip"));
    }
}
