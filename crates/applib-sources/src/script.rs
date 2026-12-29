//! Reading a Chocolatey install script for the files it downloads. The script is never
//! run: only addresses and checksums it states plainly are found, and what it works out as
//! it runs is told as something it needs the internet for.

use std::collections::HashMap;

use applib_types::Arch;

/// A file a script downloads, with the checksum the script states.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Download {
    pub url: String,
    /// In lower case, 64 (SHA-256) or 128 (SHA-512) digits.
    pub checksum: String,
    /// 64-bit when the script has it under `url64bit`; otherwise for any computer, or for
    /// 32-bit ones when there is a 64-bit one too.
    pub arch: Option<Arch>,
}

#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reading {
    /// The 64-bit one first.
    pub downloads: Vec<Download>,
    /// Why the package still needs the internet.
    pub missing: Vec<String>,
}

/// Commands that download something, in lower case.
const DOWNLOADERS: &[&str] = &[
    "install-chocolateypackage",
    "install-chocolateyzippackage",
    "install-chocolateyvsixpackage",
    "install-chocolateypowershellcommand",
    "get-chocolateywebfile",
    "get-webfile",
    "get-ftpfile",
    "invoke-webrequest",
    "invoke-restmethod",
    "iwr",
    "irm",
    "curl",
    "wget",
    "start-bitstransfer",
];

#[derive(Debug, Clone, PartialEq)]
enum Tok {
    /// A quoted text, and whether `$names` in it stand for their values.
    Text(String, bool),
    Word(String),
    Sign(char),
    End,
}

/// Reads `install`, the package's chocolateyInstall.ps1; `others` are the scripts it may
/// call, with their names.
pub fn read(install: &str, others: &[(String, String)], version: &str) -> Reading {
    let mut r = Reading::default();
    for (name, text) in others {
        if let Some(cmd) = downloaders(&lex(text)).first() {
            r.missing.push(format!("{name} downloads with {cmd}"));
        }
    }
    let toks = lex(install);
    let commands = downloaders(&toks);
    if commands.is_empty() {
        return r;
    }
    let values = Values::read(&toks, version);
    let url64 = values.get(&["url64bit", "url64"]);
    let url = values.get(&["url"]);
    if commands.len() > 1 {
        r.missing.push(format!(
            "the install script downloads {} times; only what it names as url is here",
            commands.len()
        ));
    }
    if matches!((&url, &url64), (Get::None, Get::None)) {
        r.missing
            .push("the install script does not state plainly what it downloads".into());
        return r;
    }
    let both = !matches!(url, Get::None) && !matches!(url64, Get::None);
    for (url, sum, arch) in [
        (url64, &["checksum64"][..], Some(Arch::X64)),
        (url, &["checksum"][..], both.then_some(Arch::X86)),
    ] {
        let url = match url {
            Get::None => continue,
            Get::Unclear => {
                r.missing
                    .push("the install script works out an address as it runs".into());
                continue;
            }
            Get::One(u) => u,
        };
        if !url.to_ascii_lowercase().starts_with("https://") {
            r.missing.push(format!("{url} is not an https address"));
            continue;
        }
        match values.get(sum) {
            Get::One(c)
                if matches!(c.len(), 64 | 128) && c.chars().all(|c| c.is_ascii_hexdigit()) =>
            {
                r.downloads.push(Download {
                    url,
                    checksum: c.to_ascii_lowercase(),
                    arch,
                });
            }
            Get::One(_) => r
                .missing
                .push(format!("{url} has only a weak checksum (MD5 or SHA-1)")),
            _ => r
                .missing
                .push(format!("{url} has no checksum stated plainly")),
        }
    }
    r
}

/// The downloading commands a script calls.
fn downloaders(toks: &[Tok]) -> Vec<String> {
    toks.iter()
        .filter_map(|t| match t {
            Tok::Word(w) => {
                let l = w.to_ascii_lowercase();
                (DOWNLOADERS.contains(&l.as_str())
                    || l.ends_with(".downloadfile")
                    || l.ends_with(".downloadstring"))
                .then(|| w.clone())
            }
            _ => None,
        })
        .collect()
}

#[derive(Debug)]
enum Get {
    None,
    /// More than one value, or one only running the script would tell.
    Unclear,
    One(String),
}

/// What a script gives its names, in lower case: each value it is given, `None` for one
/// that is not a plain text or another name.
struct Values {
    vars: HashMap<String, Vec<Option<Tok>>>,
    /// Entries of hashtables and parameters of commands.
    keys: HashMap<String, Vec<Option<Tok>>>,
    version: String,
}

impl Values {
    fn read(toks: &[Tok], version: &str) -> Values {
        let mut v = Values {
            vars: HashMap::new(),
            keys: HashMap::new(),
            version: version.into(),
        };
        for (i, t) in toks.iter().enumerate() {
            let sign = |n: usize, c: char| toks.get(i + n) == Some(&Tok::Sign(c));
            match t {
                // `$name = …`, `$table.key = …`, `key = …`
                Tok::Word(w) if sign(1, '=') => {
                    let value = plain(&toks[i + 2..]);
                    let w = w.to_ascii_lowercase();
                    match w.strip_prefix('$') {
                        Some(n) => match n.split_once('.') {
                            Some((_, key)) => v.keys.entry(key.into()).or_default().push(value),
                            None => v.vars.entry(n.into()).or_default().push(value),
                        },
                        None => v.keys.entry(w).or_default().push(value),
                    }
                }
                // `$name += …`
                Tok::Word(w) if sign(1, '+') && sign(2, '=') => {
                    let w = w.to_ascii_lowercase();
                    let n = w.trim_start_matches('$');
                    v.vars.entry(n.into()).or_default().push(None);
                }
                // `'key' = …`, `$table['key'] = …`
                Tok::Text(k, _) if sign(1, '=') => {
                    let value = plain(&toks[i + 2..]);
                    v.keys
                        .entry(k.to_ascii_lowercase())
                        .or_default()
                        .push(value);
                }
                Tok::Text(k, _) if sign(1, ']') && sign(2, '=') => {
                    let value = plain(&toks[i + 3..]);
                    v.keys
                        .entry(k.to_ascii_lowercase())
                        .or_default()
                        .push(value);
                }
                // `-Url '…'`
                Tok::Word(w) if w.starts_with('-') && w.len() > 1 => {
                    let key = w[1..].trim_end_matches(':').to_ascii_lowercase();
                    let value = toks
                        .get(i + 1)
                        .filter(|t| match t {
                            Tok::Text(..) => true,
                            Tok::Word(w) => w.starts_with('$'),
                            _ => false,
                        })
                        .cloned();
                    v.keys.entry(key).or_default().push(value);
                }
                _ => {}
            }
        }
        v
    }

    fn get(&self, names: &[&str]) -> Get {
        // A script that passes `$url` by place has it only as a variable.
        for map in [&self.keys, &self.vars] {
            let mut found: Vec<Option<String>> = names
                .iter()
                .filter_map(|n| map.get(*n))
                .flatten()
                .map(|t| t.as_ref().and_then(|t| self.value(t, 0)))
                // Emptied, or not given.
                .filter(|v| v.as_deref() != Some(""))
                .collect();
            found.sort();
            found.dedup();
            match found.len() {
                0 => {}
                1 => return found.remove(0).map_or(Get::Unclear, Get::One),
                _ => return Get::Unclear,
            }
        }
        Get::None
    }

    fn value(&self, t: &Tok, depth: u8) -> Option<String> {
        match t {
            Tok::Text(s, false) => Some(s.trim().to_string()),
            Tok::Text(s, true) => self.expand(s, depth).map(|s| s.trim().to_string()),
            Tok::Word(w) => self.name(w.strip_prefix('$')?, depth),
            _ => None,
        }
    }

    fn name(&self, n: &str, depth: u8) -> Option<String> {
        let n = n.to_ascii_lowercase();
        if n == "env:chocolateypackageversion" {
            return Some(self.version.clone());
        }
        if depth > 5 {
            return None;
        }
        // A variable, or an entry of a table: `$packageArgs.url`.
        let given = match n.split_once('.') {
            Some((_, key)) => self.keys.get(key)?,
            None => self.vars.get(&n)?,
        };
        let mut all: Vec<_> = given
            .iter()
            .map(|t| t.as_ref().and_then(|t| self.value(t, depth + 1)))
            .collect();
        all.dedup();
        if all.len() == 1 { all.remove(0) } else { None }
    }

    /// A "…" text with the names in it replaced by their values.
    fn expand(&self, s: &str, depth: u8) -> Option<String> {
        let mut out = String::new();
        let mut rest = s;
        while let Some(i) = rest.find('$') {
            out.push_str(&rest[..i]);
            rest = &rest[i + 1..];
            let (name, after) = if let Some(r) = rest.strip_prefix("($") {
                let end = r.find(')')?;
                (&r[..end], &r[end + 1..])
            } else if let Some(r) = rest.strip_prefix('{') {
                let end = r.find('}')?;
                (&r[..end], &r[end + 1..])
            } else {
                // `$env:x` and `$x`; a dot after a name in a text ends it.
                let end = rest
                    .find(|c: char| !c.is_alphanumeric() && c != '_' && c != ':')
                    .unwrap_or(rest.len());
                (&rest[..end], &rest[end..])
            };
            out.push_str(&self.name(name, depth)?);
            rest = after;
        }
        out.push_str(rest);
        Some(out)
    }
}

/// The value after a `=`, when it is a single text or name.
fn plain(toks: &[Tok]) -> Option<Tok> {
    let end = |t: Option<&Tok>| matches!(t, None | Some(Tok::End | Tok::Sign('}' | ')')));
    match toks {
        [t @ (Tok::Text(..) | Tok::Word(_)), rest @ ..] if end(rest.first()) => Some(t.clone()),
        _ => None,
    }
}

/// Splits PowerShell into the few things looked for here; comments are left out.
fn lex(text: &str) -> Vec<Tok> {
    let c: Vec<char> = text.trim_start_matches('\u{feff}').chars().collect();
    let at = |i: usize| c.get(i).copied();
    let mut toks = Vec::new();
    let mut i = 0;
    while let Some(ch) = at(i) {
        match ch {
            '\n' | ';' => {
                toks.push(Tok::End);
                i += 1;
            }
            // A line that goes on.
            '`' => {
                i += 1;
                while matches!(at(i), Some('\r' | '\n')) {
                    i += 1;
                }
            }
            c if c.is_whitespace() => i += 1,
            '<' if at(i + 1) == Some('#') => {
                i += 2;
                while at(i).is_some() && !(at(i) == Some('#') && at(i + 1) == Some('>')) {
                    i += 1;
                }
                i += 2;
            }
            '#' => {
                while at(i).is_some_and(|c| c != '\n') {
                    i += 1;
                }
            }
            // A text over several lines, which ends with its quote first on a line.
            '@' if matches!(at(i + 1), Some('"' | '\'')) => {
                let q = at(i + 1);
                i += 2;
                while at(i).is_some()
                    && !(at(i) == Some('\n') && at(i + 1) == q && at(i + 2) == Some('@'))
                {
                    i += 1;
                }
                i += 3;
                toks.push(Tok::Sign('@'));
            }
            '"' | '\'' => {
                let mut s = String::new();
                i += 1;
                while let Some(x) = at(i) {
                    if x == ch && at(i + 1) == Some(ch) {
                        s.push(ch);
                        i += 2;
                    } else if x == ch {
                        break;
                    } else if x == '`' && ch == '"' {
                        s.extend(at(i + 1));
                        i += 2;
                    } else {
                        s.push(x);
                        i += 1;
                    }
                }
                i += 1;
                toks.push(Tok::Text(s, ch == '"'));
            }
            c if word(c) || (c == '$' && at(i + 1).is_some_and(|n| word(n) || n == '{')) => {
                let mut s = String::new();
                if c == '$' {
                    s.push('$');
                    i += 1;
                    if at(i) == Some('{') {
                        i += 1;
                        while let Some(x) = at(i).filter(|x| *x != '}') {
                            s.push(x);
                            i += 1;
                        }
                        i += 1;
                    }
                }
                while let Some(x) = at(i).filter(|x| word(*x)) {
                    s.push(x);
                    i += 1;
                }
                toks.push(Tok::Word(s));
            }
            other => {
                toks.push(Tok::Sign(other));
                i += 1;
            }
        }
    }
    toks
}

fn word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '-' | ':' | '.' | '\\')
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "38f8e08fb2342364c0f3b931824a02aad65e9574bd9c103dbdab558999c0793f";
    const B: &str = "D5659CE5FFF6C59A2A74A5E7C3C8AE5D0D353A1FB8700240B9A01090BA17E701";

    fn one(text: &str) -> Reading {
        read(text, &[], "1.2.3")
    }

    #[test]
    fn a_table_with_both_addresses() {
        let r = one(&format!(
            "$packageArgs = @{{\n  packageName = 'x'  # url = 'https://no'\n  url = 'https://a/x86.msi'\n  url64bit = \"https://a/$env:ChocolateyPackageVersion/x64.msi\"\n  checksum = '{A}'\n  checksum64 = '{B}'\n  silentArgs = \"/l `\"$($env:TEMP)\\x.log`\"\"\n}}\nInstall-ChocolateyPackage @packageArgs"
        ));
        assert!(r.missing.is_empty(), "{r:?}");
        assert_eq!(r.downloads[0].url, "https://a/1.2.3/x64.msi");
        assert_eq!(r.downloads[0].checksum, B.to_lowercase());
        assert_eq!(r.downloads[0].arch, Some(Arch::X64));
        assert_eq!(r.downloads[1].arch, Some(Arch::X86));
    }

    #[test]
    fn values_that_go_through_variables() {
        let r = one(&format!(
            "$checksum64 = '{A}'\n$v = '7.3'\n$url64 = \"https://cdn/${{v}}/Full.msi\"\n$packageArgs = @{{\n url64 = $url64\n checksum64 = $checksum64\n}}\nInstall-ChocolateyPackage @packageArgs"
        ));
        assert_eq!(r.downloads[0].url, "https://cdn/7.3/Full.msi");
        assert!(r.missing.is_empty(), "{r:?}");
    }

    #[test]
    fn parameters_and_places() {
        let r = one(&format!(
            "Install-ChocolateyPackage -PackageName 'x' `\n  -Url 'https://a/x.exe' -Checksum '{A}'"
        ));
        assert_eq!(r.downloads.len(), 1);
        assert_eq!(r.downloads[0].arch, None);
        let r = one(&format!(
            "$url = 'https://a/x.exe'; $checksum = '{A}'\nInstall-ChocolateyPackage $name 'exe' '/S' $url -checksum $checksum"
        ));
        assert_eq!(r.downloads.len(), 1, "{r:?}");
    }

    #[test]
    fn an_installer_in_the_package_needs_no_internet() {
        let r = one(
            "$packageArgs = @{ file = \"$toolsDir\\a.exe\"; url = '' }\nInstall-ChocolateyInstallPackage @packageArgs # Install-ChocolateyPackage",
        );
        assert_eq!(r, Reading::default());
    }

    #[test]
    fn what_only_running_it_would_tell_is_not_guessed() {
        for (text, why) in [
            (
                format!("$a=@{{url=(Get-Latest).url; checksum='{A}'}}\nInstall-ChocolateyPackage @a"),
                "works out",
            ),
            (
                format!(
                    "if ($x) {{ $url='https://a' }} else {{ $url='https://b' }}\nInstall-ChocolateyPackage -Url $url -Checksum '{A}'"
                ),
                "works out",
            ),
            (
                format!("$url='https://a'; $url += '/b.exe'\nInstall-ChocolateyPackage -Url $url -Checksum '{A}'"),
                "works out",
            ),
            (
                "Install-ChocolateyPackage -Url 'https://a/b.exe'".into(),
                "no checksum",
            ),
            (
                "Install-ChocolateyPackage -Url 'https://a/b.exe' -Checksum 'd41d8cd98f00b204e9800998ecf8427e'".into(),
                "weak checksum",
            ),
            (
                format!("Install-ChocolateyPackage -Url 'http://a/b.exe' -Checksum '{A}'"),
                "not an https",
            ),
            ("Install-ChocolateyPackage 'n' 'exe' '/S' 'https://a/b.exe'".into(), "plainly"),
            ("(New-Object Net.WebClient).DownloadFile($u, $f)".into(), "plainly"),
        ] {
            let r = one(&text);
            assert!(r.downloads.is_empty(), "{text}: {r:?}");
            assert!(r.missing[0].contains(why), "{text}: {r:?}");
        }
    }

    #[test]
    fn a_helper_that_downloads_is_told() {
        let r = read(
            "Install-It",
            &[("helpers.ps1".into(), "Invoke-WebRequest $u".into())],
            "1",
        );
        assert_eq!(r.missing, ["helpers.ps1 downloads with Invoke-WebRequest"]);
    }

    #[test]
    fn odd_scripts_do_not_break_the_reading() {
        for t in [
            "\"",
            "'",
            "@\"",
            "<#",
            "$",
            "${",
            "\"$(",
            "\"${",
            "`",
            "$a.=",
            "=",
            "é$é = 'å'",
        ] {
            let _ = one(&format!("Install-ChocolateyPackage\n{t}"));
            let _ = one(&format!("$url = {t}\nInstall-ChocolateyPackage"));
        }
        let _ = one("$url = \"$url\"; Install-ChocolateyPackage -Url $url");
    }
}
