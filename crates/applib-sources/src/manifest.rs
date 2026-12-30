//! What a WinGet manifest tells a packager, ready to be shown.

use applib_types::{Info, Section};
use saphyr::{ScalarStyle, Yaml, YamlLoader};
use saphyr_parser::Parser;
use serde_json::Value;

/// A manifest's values as they are written: `1.10` is a version and `001` a file extension, and
/// both would lose digits as numbers.
fn read(yaml: &str) -> Option<Value> {
    let mut loader = YamlLoader::<Yaml>::default();
    loader.early_parse(false);
    // A manifest that names a field twice is still shown, with the last of the two.
    loader.allow_duplicate_keys(true);
    let yaml = yaml.trim_start_matches('\u{feff}');
    Parser::new_from_str(yaml).load(&mut loader, true).ok()?;
    if loader.error().is_some() {
        return None;
    }
    loader.into_documents().first().map(value)
}

fn value(node: &Yaml) -> Value {
    match node {
        Yaml::Representation(s, ScalarStyle::Plain, _) => match s.as_ref() {
            "" | "~" | "null" | "Null" | "NULL" => Value::Null,
            "true" | "True" | "TRUE" => Value::Bool(true),
            "false" | "False" | "FALSE" => Value::Bool(false),
            s => Value::String(s.into()),
        },
        Yaml::Representation(s, ..) => Value::String(s.to_string()),
        Yaml::Sequence(all) => all.iter().map(value).collect(),
        Yaml::Mapping(all) => Value::Object(
            all.iter()
                .filter_map(|(k, v)| match k {
                    Yaml::Representation(k, ..) => Some((k.to_string(), value(v))),
                    _ => None,
                })
                .collect(),
        ),
        _ => Value::Null,
    }
}

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Bool(b) => Some(if *b { "Yes" } else { "No" }.into()),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

fn list(v: &Value) -> Option<String> {
    let all: Vec<_> = v.as_array()?.iter().filter_map(text).collect();
    (!all.is_empty()).then(|| all.join(", "))
}

/// `rebootRequiredToFinish` as `reboot required to finish`.
fn words(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push(' ');
        }
        out.extend(c.to_lowercase());
    }
    out
}

pub fn info(yaml: &str) -> Option<Info> {
    let m: Value = read(yaml)?;
    let installer = &m["Installers"][0];
    // What all installers have in common may stand once, above them.
    let of = |key: &str| match &installer[key] {
        Value::Null => m[key].clone(),
        v => v.clone(),
    };
    let top = |key: &str| text(&m[key]);
    let switches = of("InstallerSwitches");
    let entries = of("AppsAndFeaturesEntries");
    let entry = |key: &str| {
        let mut all: Vec<_> = entries
            .as_array()?
            .iter()
            .filter_map(|e| text(&e[key]))
            .collect();
        all.dedup();
        (!all.is_empty()).then(|| all.join(", "))
    };
    let needs = of("Dependencies");
    let packages = needs["PackageDependencies"].as_array().map(|all| {
        let ids: Vec<_> = all
            .iter()
            .filter_map(|p| text(&p["PackageIdentifier"]))
            .collect();
        ids.join(", ")
    });
    let kind = match (text(&of("InstallerType")), text(&of("NestedInstallerType"))) {
        (Some(a), Some(b)) => Some(format!("{a} with {b}")),
        (a, _) => a,
    };

    let mut about = vec![
        ("Homepage", top("PackageUrl")),
        ("Publisher", top("PublisherUrl")),
        ("Support", top("PublisherSupportUrl")),
        ("License", top("License")),
        ("License text", top("LicenseUrl")),
        ("Copyright", top("Copyright")),
        ("Release notes", top("ReleaseNotesUrl")),
    ];
    for d in m["Documentations"].as_array().into_iter().flatten() {
        about.push(("Documentation", text(&d["DocumentUrl"])));
    }
    about.push(("Tags", list(&m["Tags"])));

    let codes = of("ExpectedReturnCodes");
    let codes: Vec<(String, String)> = codes
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|c| {
            Some((
                text(&c["InstallerReturnCode"])?,
                words(&text(&c["ReturnResponse"])?),
            ))
        })
        .collect();

    let sections = [
        Section::of(
            "Installation",
            vec![
                ("Installer type", kind),
                ("Silent", text(&switches["Silent"])),
                ("With progress", text(&switches["SilentWithProgress"])),
                ("Always added", text(&switches["Custom"])),
                ("Log file", text(&switches["Log"])),
                ("Other folder", text(&switches["InstallLocation"])),
                (
                    "Installs to",
                    text(&of("InstallationMetadata")["DefaultInstallLocation"]),
                ),
                (
                    "Product code",
                    text(&of("ProductCode")).or_else(|| entry("ProductCode")),
                ),
                ("Upgrade code", entry("UpgradeCode")),
                ("Name in Apps", entry("DisplayName")),
                ("Version in Apps", entry("DisplayVersion")),
                ("Package family", text(&of("PackageFamilyName"))),
                (
                    "Elevation",
                    text(&of("ElevationRequirement")).map(|e| words(&e)),
                ),
                ("Upgrade", text(&of("UpgradeBehavior")).map(|e| words(&e))),
                ("Lowest Windows", text(&of("MinimumOSVersion"))),
                ("Needs packages", packages),
                ("Needs features", list(&needs["WindowsFeatures"])),
                ("Commands", list(&of("Commands"))),
                ("Protocols", list(&of("Protocols"))),
                ("File types", list(&of("FileExtensions"))),
                ("Released", text(&of("ReleaseDate"))),
            ],
        ),
        Section::of("About", about),
        (!codes.is_empty()).then(|| Section {
            title: "Return codes".into(),
            facts: codes,
        }),
    ];
    Some(Info {
        description: top("ShortDescription").or_else(|| top("Description")),
        release_notes: top("ReleaseNotes"),
        sections: sections.into_iter().flatten().collect(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_a_packager_wants_to_know() {
        let i = info(
            r#"
PackageName: 7-Zip
ShortDescription: A file archiver.
PackageUrl: https://7-zip.org/
Tags:
- zip
- rar
ReleaseNotes: '- One

  - Two'
InstallerType: wix
Installers:
- Architecture: x64
  ProductCode: '{23170F69}'
  InstallerSwitches:
    Silent: /quiet /norestart
  AppsAndFeaturesEntries:
  - UpgradeCode: '{0000}'
  ExpectedReturnCodes:
  - InstallerReturnCode: 3010
    ReturnResponse: rebootRequiredToFinish
- ProductCode: '{other}'
"#,
        )
        .unwrap();
        assert_eq!(i.description.as_deref(), Some("A file archiver."));
        assert_eq!(i.release_notes.as_deref(), Some("- One\n- Two"));
        let fact = |section: usize, name: &str| {
            let f = i.sections[section].facts.iter().find(|(n, _)| n == name);
            f.map(|(_, v)| v.as_str())
        };
        assert_eq!(fact(0, "Installer type"), Some("wix"));
        assert_eq!(fact(0, "Silent"), Some("/quiet /norestart"));
        assert_eq!(fact(0, "Product code"), Some("{23170F69}"));
        assert_eq!(fact(0, "Upgrade code"), Some("{0000}"));
        assert_eq!(fact(0, "Commands"), None);
        assert_eq!(fact(1, "Tags"), Some("zip, rar"));
        assert_eq!(fact(2, "3010"), Some("reboot required to finish"));
        assert_eq!(info("[not: {closed"), None);
    }

    #[test]
    fn values_are_shown_as_they_are_written() {
        let m = read(
            "\u{feff}V: 1.10\nE:\n- 001\n- 7z\nQ: 'true'\nB: true\nN: ~\nG:\nD: 2026-06-20\nT: 1\nT: 2\n",
        )
        .unwrap();
        assert_eq!(text(&m["V"]).as_deref(), Some("1.10"));
        assert_eq!(list(&m["E"]).as_deref(), Some("001, 7z"));
        assert_eq!(text(&m["Q"]).as_deref(), Some("true"));
        assert_eq!(text(&m["B"]).as_deref(), Some("Yes"));
        assert_eq!((text(&m["N"]), text(&m["G"])), (None, None));
        assert_eq!(text(&m["D"]).as_deref(), Some("2026-06-20"));
        assert_eq!(text(&m["T"]).as_deref(), Some("2"));
    }

    /// A few lines that would unfold to billions of values are refused, and at once.
    #[test]
    fn a_manifest_that_unfolds_without_end_is_refused() {
        let mut bomb = String::from("a0: &a0 [x, x, x, x, x, x, x, x, x]\n");
        for i in 1..12 {
            let again = vec![format!("*a{}", i - 1); 9].join(", ");
            bomb += &format!("a{i}: &a{i} [{again}]\n");
        }
        assert_eq!(read(&bomb), None);
    }
}
