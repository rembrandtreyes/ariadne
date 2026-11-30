//! Index-run metadata: when the index was last written, how long it took,
//! and the git commit window churn was measured over.
//!
//! Keys written here (all in the `metadata` table):
//! - `last_indexed`: RFC 3339 UTC timestamp, after every full or incremental index
//! - `index_duration_ms`: wall time of that run
//! - `git_commit_count`, `git_first_commit_date`, `git_last_commit_date`
//!   (`YYYY-MM-DD`): only when git history was walked

use crate::db::Database;

pub const LAST_INDEXED: &str = "last_indexed";
pub const INDEX_DURATION_MS: &str = "index_duration_ms";
pub const GIT_COMMIT_COUNT: &str = "git_commit_count";
pub const GIT_FIRST_COMMIT_DATE: &str = "git_first_commit_date";
pub const GIT_LAST_COMMIT_DATE: &str = "git_last_commit_date";
pub const PIPELINE_GENERATION: &str = "pipeline_generation";

/// Record that an index run (full or incremental) just finished.
pub fn record_index_run(db: &Database, duration_ms: u64) -> anyhow::Result<()> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    db.set_metadata(LAST_INDEXED, &format_rfc3339_utc(now))?;
    db.set_metadata(INDEX_DURATION_MS, &duration_ms.to_string())?;
    Ok(())
}

/// Record the git commit window (commit count and first/last commit dates,
/// from unix timestamps). Writes nothing for an empty window.
pub fn record_git_window(db: &Database, commit_times: &[i64]) -> anyhow::Result<()> {
    let (Some(first), Some(last)) = (
        commit_times.iter().copied().min(),
        commit_times.iter().copied().max(),
    ) else {
        return Ok(());
    };
    db.set_metadata(GIT_COMMIT_COUNT, &commit_times.len().to_string())?;
    db.set_metadata(GIT_FIRST_COMMIT_DATE, &format_date_utc(first))?;
    db.set_metadata(GIT_LAST_COMMIT_DATE, &format_date_utc(last))?;
    Ok(())
}

/// Days since 1970-01-01 → (year, month, day) in the proleptic Gregorian
/// calendar (Howard Hinnant's `civil_from_days`).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// Format unix seconds as a UTC date, `YYYY-MM-DD`.
pub fn format_date_utc(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// Format unix seconds as an RFC 3339 UTC timestamp, `YYYY-MM-DDTHH:MM:SSZ`.
pub fn format_rfc3339_utc(secs: i64) -> String {
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let rem = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}Z",
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_known_instants() {
        assert_eq!(format_rfc3339_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_date_utc(951_782_400), "2000-02-29");
        // 2026-11-30T16:10:00Z
        assert_eq!(format_rfc3339_utc(1_796_055_000), "2026-11-30T16:10:00Z");
        assert_eq!(format_date_utc(-1), "1969-12-31");
    }
}
