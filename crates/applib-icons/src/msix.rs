//! The logo of an MSIX or APPX package, or of the first application in a bundle.

use std::io::{Read, Seek};
use std::path::Path;

pub fn read(path: &Path) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::fs::File::open(path).ok()?).ok()?;
    if let Some(png) = package(&mut zip) {
        return Some(png);
    }
    let bundle = text(read_entry(&mut zip, "AppxMetadata/AppxBundleManifest.xml")?);
    let first = all_attributes(&bundle, "Package")
        .iter()
        .filter(|p| get(p, "Type").is_none_or(|t| t.eq_ignore_ascii_case("application")))
        .find_map(|p| get(p, "FileName"))?;
    let inner = read_entry(&mut zip, &first)?;
    package(&mut zip::ZipArchive::new(std::io::Cursor::new(inner)).ok()?)
}

fn package<R: Read + Seek>(zip: &mut zip::ZipArchive<R>) -> Option<Vec<u8>> {
    let manifest = text(read_entry(zip, "AppxManifest.xml")?);
    logo_png(zip, &element_text(&manifest, "Logo")?)
}

/// Every `<tag ...>` in `xml`. A tag ends at the next `>` or, when it is not closed, at the
/// next `<`: no text is read as part of two tags, so what is kept grows with the manifest's
/// size and not with its square.
fn all_attributes(xml: &str, tag: &str) -> Vec<Vec<(String, String)>> {
    let mut out = Vec::new();
    let mut rest = xml;
    while let Some(start) = rest.find('<') {
        rest = &rest[start + 1..];
        let Some(end) = rest.find(['<', '>']) else {
            break;
        };
        let (inside, after) = rest.split_at(end);
        rest = after;
        let name_end = inside
            .find(|c: char| c.is_whitespace() || c == '/')
            .unwrap_or(inside.len());
        if inside[..name_end].rsplit(':').next() == Some(tag) {
            out.push(parse_attributes(&inside[name_end..]));
        }
    }
    out
}

fn parse_attributes(s: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut rest = s;
    while let Some(eq) = rest.find('=') {
        let key = rest[..eq].trim().to_string();
        let after = rest[eq + 1..].trim_start();
        let Some(quote) = after.chars().next().filter(|c| *c == '"' || *c == '\'') else {
            break;
        };
        let Some(close) = after[1..].find(quote) else {
            break;
        };
        out.push((key, unescape(&after[1..1 + close])));
        rest = &after[close + 2..];
    }
    out
}

fn get(attrs: &[(String, String)], key: &str) -> Option<String> {
    attrs.iter().find(|(k, _)| k == key).map(|(_, v)| v.clone())
}

/// The text of the first `<tag>text</tag>`.
fn element_text(xml: &str, tag: &str) -> Option<String> {
    let open = format!("<{tag}>");
    let start = xml.find(&open)? + open.len();
    let end = xml[start..].find('<')? + start;
    let t = unescape(xml[start..end].trim());
    (!t.is_empty()).then_some(t)
}

fn unescape(s: &str) -> String {
    s.replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}

fn read_entry<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let f = zip.by_name(name).ok()?;
    let lower = name.to_ascii_lowercase();
    let max = if lower.ends_with(".xml") {
        crate::MAX_TEXT
    } else if lower.ends_with(".appx") || lower.ends_with(".msix") {
        crate::MAX_BLOB
    } else {
        crate::MAX_ICON
    };
    // The size in the header is the packer's claim; the read is capped either way.
    if f.size() > max {
        return None;
    }
    crate::read_limited(f, max).ok()
}

fn text(bytes: Vec<u8>) -> String {
    String::from_utf8_lossy(&bytes)
        .trim_start_matches('\u{feff}')
        .to_string()
}

/// The logo at `logo` or its scaled variants (`Logo.scale-200.png`), largest first.
fn logo_png<R: Read + Seek>(zip: &mut zip::ZipArchive<R>, logo: &str) -> Option<Vec<u8>> {
    let logo = logo.replace('\\', "/");
    if let Some(b) = read_entry(zip, &logo) {
        return Some(b);
    }
    let (stem, ext) = logo.rsplit_once('.')?;
    let mut variants: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.into_owned()))
        .filter(|n| {
            n.split_at_checked(stem.len())
                .is_some_and(|(start, rest)| !rest.is_empty() && start.eq_ignore_ascii_case(stem))
                && n.to_ascii_lowercase()
                    .ends_with(&format!(".{}", ext.to_ascii_lowercase()))
        })
        .collect();
    variants.sort_by_key(|n| std::cmp::Reverse(scale(n)));
    variants.into_iter().find_map(|n| read_entry(zip, &n))
}

fn scale(name: &str) -> u32 {
    // `scale-200`: the number is the part after the word.
    let mut parts = name.split(['.', '_', '-']);
    parts
        .find(|p| p.eq_ignore_ascii_case("scale") || p.eq_ignore_ascii_case("targetsize"))
        .and_then(|_| parts.next())
        .and_then(|n| n.parse().ok())
        .unwrap_or(0)
}
