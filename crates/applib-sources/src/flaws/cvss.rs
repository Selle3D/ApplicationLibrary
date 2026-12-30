//! The score of a CVSS 3 vector, for reports that give only the vector.

/// In tenths. CVSS 4 has no formula, only a table, and is not scored here.
pub fn score(vector: &str) -> Option<u8> {
    let rest = vector
        .strip_prefix("CVSS:3.1/")
        .or_else(|| vector.strip_prefix("CVSS:3.0/"))?;
    let of = |name: &str| {
        rest.split('/')
            .find_map(|m| m.split_once(':').filter(|(n, _)| *n == name))
            .map(|(_, v)| v)
    };
    let changed = match of("S")? {
        "C" => true,
        "U" => false,
        _ => return None,
    };
    let av = match of("AV")? {
        "N" => 0.85,
        "A" => 0.62,
        "L" => 0.55,
        "P" => 0.2,
        _ => return None,
    };
    let ac = match of("AC")? {
        "L" => 0.77,
        "H" => 0.44,
        _ => return None,
    };
    let pr = match (of("PR")?, changed) {
        ("N", _) => 0.85,
        ("L", false) => 0.62,
        ("L", true) => 0.68,
        ("H", false) => 0.27,
        ("H", true) => 0.5,
        _ => return None,
    };
    let ui = match of("UI")? {
        "N" => 0.85,
        "R" => 0.62,
        _ => return None,
    };
    let harm = |name: &str| match of(name)? {
        "H" => Some(0.56),
        "L" => Some(0.22),
        "N" => Some(0.0),
        _ => None,
    };
    let base: f64 = 1.0 - (1.0 - harm("C")?) * (1.0 - harm("I")?) * (1.0 - harm("A")?);
    let impact = if changed {
        7.52 * (base - 0.029) - 3.25 * (base - 0.02).powi(15)
    } else {
        6.42 * base
    };
    if impact <= 0.0 {
        return Some(0);
    }
    let sum = impact + 8.22 * av * ac * pr * ui;
    let sum = if changed { 1.08 * sum } else { sum }.min(10.0);
    // Rounded up to a tenth, in whole numbers as the specification does it.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    let fine = (sum * 100_000.0).round() as u32;
    u8::try_from(fine.div_ceil(10_000)).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn scores() {
        for (vector, score) in [
            ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:U/C:H/I:H/A:H", Some(98)),
            ("CVSS:3.1/AV:L/AC:L/PR:N/UI:R/S:U/C:H/I:H/A:H", Some(78)),
            ("CVSS:3.0/AV:L/AC:H/PR:N/UI:R/S:U/C:H/I:H/A:H", Some(70)),
            ("CVSS:3.1/AV:N/AC:L/PR:N/UI:R/S:C/C:L/I:L/A:N", Some(61)),
            ("CVSS:3.1/AV:N/AC:L/PR:N/UI:N/S:C/C:H/I:H/A:H", Some(100)),
            ("CVSS:3.1/AV:L/AC:L/PR:N/UI:N/S:U/C:N/I:N/A:N", Some(0)),
            ("CVSS:4.0/AV:L/AC:H/AT:N/PR:N/UI:N/VC:H/VI:H/VA:H", None),
            ("CVSS:3.1/AV:N", None),
        ] {
            assert_eq!(super::score(vector), score, "{vector}");
        }
    }
}
