//! A policy date must be a day the calendar has (#20604). `2027-02-30` used
//! to load as a valid `expires` because only the month and a day of 1 to 31
//! were checked; a mistyped date then read as valid or as already expired.

use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct ScratchDir(PathBuf);

impl Drop for ScratchDir {
    fn drop(&mut self) {
        if let Ok(()) = std::fs::remove_dir_all(&self.0) {}
    }
}

/// Exit code and stderr of `config validate` over a suppressions manifest
/// whose one entry carries `date_line`.
fn validate(date_line: &str) -> Result<(Option<i32>, String), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-policy-dates-{}-{}",
        std::process::id(),
        COUNTER.fetch_add(1, Ordering::Relaxed)
    ));
    let _guard = ScratchDir(dir.clone());
    std::fs::create_dir_all(dir.join(".ripr")).map_err(|error| format!("create dir: {error}"))?;
    std::fs::write(
        dir.join(".ripr/suppressions.toml"),
        format!(
            "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\npath = \"src/lib.rs\"\nfunction = \"discount\"\nreason = \"accepted\"\nowner = \"team\"\n{date_line}\n"
        ),
    )
    .map_err(|error| format!("write manifest: {error}"))?;
    let output = Command::new(env!("CARGO_BIN_EXE_ripr"))
        .current_dir(&dir)
        .args(["config", "validate", "--root", "."])
        .output()
        .map_err(|error| format!("spawn ripr: {error}"))?;
    Ok((
        output.status.code(),
        String::from_utf8_lossy(&output.stderr).into_owned(),
    ))
}

#[test]
fn a_day_its_month_does_not_have_is_refused_with_the_reason() -> Result<(), String> {
    for (date_line, reason) in [
        (
            "expires = \"2027-02-30\"",
            "`expires` `2027-02-30` is not a calendar date: February 2027 has 28 days",
        ),
        (
            "expires = \"2027-02-29\"",
            "`expires` `2027-02-29` is not a calendar date: February 2027 has 28 days",
        ),
        (
            "review_by = \"2027-06-31\"",
            "`review_by` `2027-06-31` is not a calendar date: June 2027 has 30 days",
        ),
    ] {
        let (code, stderr) = validate(date_line)?;
        assert_eq!(code, Some(2), "{date_line}: {stderr}");
        assert!(stderr.contains(reason), "{date_line}: {stderr}");
    }
    Ok(())
}

#[test]
fn real_days_load_and_wrong_shapes_keep_their_message() -> Result<(), String> {
    for date_line in [
        "expires = \"2028-02-29\"",
        "expires = \"2027-12-31\"",
        "review_by = \"2027-06-30\"",
    ] {
        let (code, stderr) = validate(date_line)?;
        assert_eq!(code, Some(0), "{date_line}: {stderr}");
    }
    let (code, stderr) = validate("expires = \"2027-13-45\"")?;
    assert_eq!(code, Some(2), "{stderr}");
    assert!(
        stderr.contains("`expires` `2027-13-45` is not in YYYY-MM-DD format"),
        "{stderr}"
    );
    Ok(())
}
