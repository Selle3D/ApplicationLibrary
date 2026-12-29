//! What a WinGet manifest tells a packager, ready to be shown.

use applib_types::{Info, Section};
use serde_yaml_ng::Value;

fn text(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.trim().to_string()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(if *b { "Yes" } else { "No" }.into()),
        _ => None,
    }
    .filter(|s| !s.is_empty())
}

fn list(v: &Value) -> Option<String> {
    let all: Vec<_> = v.as_sequence()?.iter().filter_map(text).collect();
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
    let m: Value = serde_yaml_ng::from_str(yaml).ok()?;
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
            .as_sequence()?
            .iter()
            .filter_map(|e| text(&e[key]))
            .collect();
        all.dedup();
        (!all.is_empty()).then(|| all.join(", "))
    };
    let needs = of("Dependencies");
    let packages = needs["PackageDependencies"].as_sequence().map(|all| {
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
    for d in m["Documentations"].as_sequence().into_iter().flatten() {
        about.push(("Documentation", text(&d["DocumentUrl"])));
    }
    about.push(("Tags", list(&m["Tags"])));

    let codes = of("ExpectedReturnCodes");
    let codes: Vec<(String, String)> = codes
        .as_sequence()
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
}
