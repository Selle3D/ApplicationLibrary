//! Who did something and when, for the records.

/// `selle on PC-01`.
pub fn who() -> String {
    let var = |n: &str| std::env::var(n).unwrap_or_else(|_| "?".into());
    format!("{} on {}", var("USERNAME"), var("COMPUTERNAME"))
}

/// The time in UTC, as `2026-12-29T14:05:09Z`.
pub fn now() -> String {
    ago(0)
}

/// The time so many seconds ago, as [`now`] writes it.
pub fn ago(before: u64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    stamp(secs.saturating_sub(before))
}

fn stamp(secs: u64) -> String {
    let (days, s) = (secs / 86_400, secs % 86_400);
    // Days to a date, counted in 400-year spans from 1 March of year 0.
    let z = days + 719_468;
    let (era, doe) = (z / 146_097, z % 146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn dates() {
        assert_eq!(super::stamp(0), "1970-01-01T00:00:00Z");
        assert_eq!(super::stamp(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(super::stamp(1_798_761_599), "2026-12-31T23:59:59Z");
    }
}
