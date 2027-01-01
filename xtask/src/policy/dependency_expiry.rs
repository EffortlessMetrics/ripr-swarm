use std::fs;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

const EXPIRY_MARKER: &str = "expires:";

const BOUND_FILES_HEADING: &str = "## Bound files";

const POST_0_11_DEFER_OWNER: &str = "#5084";
const POST_0_11_DEFER_LINKED_REVISIT: &str = "#3811";
const POST_0_11_DEFER_SECTION_MARKER: &str = "Post-0.11 dependency refresh tracker";

pub(crate) fn check_post_0_11_dependency_defer_tracking(path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    check_post_0_11_dependency_defer_tracking_text(&text, path)
}

fn check_post_0_11_dependency_defer_tracking_text(text: &str, path: &Path) -> Result<(), String> {
    let path_label = path.display();
    let Some(start) = text.find(POST_0_11_DEFER_SECTION_MARKER) else {
        return Err(format!(
            "{path_label}: missing `{POST_0_11_DEFER_SECTION_MARKER}` section for post-0.11 `oxc_*`/`sha2` deferrals"
        ));
    };
    let section_end = text[start..]
        .find("\n### ")
        .map(|offset| start + offset)
        .unwrap_or(text.len());
    let section = &text[start..section_end];

    let mut saw_owner_line = false;
    let mut saw_linked_revisit_line = false;
    for line in section.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("Owner issue:") {
            saw_owner_line = true;
            if !trimmed.contains(POST_0_11_DEFER_OWNER) {
                return Err(format!(
                    "{path_label}: `Owner issue:` must name {POST_0_11_DEFER_OWNER}, not a different owner"
                ));
            }
        }
        if trimmed.starts_with("Linked revisit:") {
            saw_linked_revisit_line = true;
            if !trimmed.contains(POST_0_11_DEFER_LINKED_REVISIT) {
                return Err(format!(
                    "{path_label}: `Linked revisit:` must name {POST_0_11_DEFER_LINKED_REVISIT}"
                ));
            }
        }
    }
    if !saw_owner_line {
        return Err(format!(
            "{path_label}: post-0.11 defer tracker is missing an `Owner issue:` line"
        ));
    }
    if !saw_linked_revisit_line {
        return Err(format!(
            "{path_label}: post-0.11 defer tracker is missing a `Linked revisit:` line"
        ));
    }

    for required in ["Revisit trigger:", "`oxc_*`", "`sha2`"] {
        if !section.contains(required) {
            return Err(format!(
                "{path_label}: post-0.11 defer tracker is missing required marker `{required}`"
            ));
        }
    }
    for required in ["safe_defer_post_0_11", "| `oxc_*` |", "| `sha2` |"] {
        if !text.contains(required) {
            return Err(format!(
                "{path_label}: dependency graph receipt is missing required defer row `{required}`"
            ));
        }
    }
    Ok(())
}

pub(crate) fn check_dependency_suppression_expiry(path: &Path) -> Result<(), String> {
    let text = fs::read_to_string(path)
        .map_err(|error| format!("failed to read {}: {error}", path.display()))?;
    let today = utc_date_string();
    check_dependency_suppression_expiry_text(&text, &today)
}

/// The receipt states that any later change to one of its bound files
/// invalidates it, and nothing read that claim: the digests were recorded once
/// and never recomputed, so a receipt whose files had all moved on still
/// passed every gate that touched it.
///
/// Every row of the receipt's `## Bound files` table is recomputed here, so a
/// drifted receipt is red and names the file. The bound files change with
/// ordinary development, so only `release-readiness` calls this; recording the
/// receipt again belongs to cutting the release.
pub(crate) fn check_dependency_receipt_bound_files(
    receipt: &Path,
    root: &Path,
) -> Result<(), String> {
    let text = fs::read_to_string(receipt)
        .map_err(|error| format!("failed to read {}: {error}", receipt.display()))?;
    let path_label = receipt.display();
    let rows = bound_file_rows(&text).ok_or_else(|| {
        format!("{path_label}: missing `{BOUND_FILES_HEADING}` table of bound file digests")
    })?;
    if rows.is_empty() {
        return Err(format!(
            "{path_label}: `{BOUND_FILES_HEADING}` binds no file, so the receipt claims nothing"
        ));
    }

    let mut drifted = Vec::new();
    for (file, recorded) in rows {
        let bytes = match fs::read(root.join(&file)) {
            Ok(bytes) => bytes,
            Err(error) => {
                drifted.push(format!("{file}: unreadable ({error})"));
                continue;
            }
        };
        let observed = crate::blind_journey::sha256_hex(&bytes);
        if !observed.eq_ignore_ascii_case(&recorded) {
            drifted.push(format!(
                "{file}: receipt records {recorded}, file is {observed}"
            ));
        }
    }
    if drifted.is_empty() {
        Ok(())
    } else {
        Err(format!(
            "{path_label}: bound file digests no longer match the working tree, so this receipt is invalid:\n  {}",
            drifted.join("\n  ")
        ))
    }
}

/// `(file, recorded digest)` for every row of the receipt's bound-file table.
///
/// A row is a line whose first two cells are both backtick-quoted, which skips
/// the header row and the `|---|---|` separator without matching on their text.
fn bound_file_rows(text: &str) -> Option<Vec<(String, String)>> {
    let start = text.find(BOUND_FILES_HEADING)?;
    let rest = &text[start + BOUND_FILES_HEADING.len()..];
    let section = match rest.find("\n## ") {
        Some(offset) => &rest[..offset],
        None => rest,
    };
    let mut rows = Vec::new();
    for line in section.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') {
            continue;
        }
        let mut cells = trimmed.trim_matches('|').split('|').map(str::trim);
        let (Some(file), Some(digest)) = (cells.next(), cells.next()) else {
            continue;
        };
        let (Some(file), Some(digest)) = (backticked(file), backticked(digest)) else {
            continue;
        };
        rows.push((file.to_string(), digest.to_string()));
    }
    Some(rows)
}

fn backticked(cell: &str) -> Option<&str> {
    cell.strip_prefix('`')?.strip_suffix('`')
}

pub(super) fn check_dependency_suppression_expiry_text(
    text: &str,
    today: &str,
) -> Result<(), String> {
    let mut in_advisories = false;
    let mut in_ignore = false;
    let mut checked = 0usize;

    for (index, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with('[') {
            in_advisories = trimmed == "[advisories]";
            in_ignore = false;
            continue;
        }
        if in_advisories && trimmed.starts_with("ignore = [") {
            in_ignore = true;
            continue;
        }
        if in_advisories && in_ignore && trimmed.starts_with(']') {
            in_ignore = false;
            continue;
        }
        if !in_advisories || !in_ignore || trimmed.starts_with('#') {
            continue;
        }

        let Some(quote) = trimmed
            .chars()
            .next()
            .filter(|quote| *quote == '"' || *quote == '\'')
        else {
            return Err(format!(
                "deny.toml:{}: malformed advisory ignore entry",
                index + 1
            ));
        };
        let Some(remainder) = trimmed.get(1..) else {
            return Err(format!(
                "deny.toml:{}: malformed advisory ignore entry",
                index + 1
            ));
        };
        let Some(id_end) = remainder.find(quote) else {
            return Err(format!(
                "deny.toml:{}: malformed advisory ignore entry",
                index + 1
            ));
        };
        let Some(id) = trimmed.get(1..id_end + 1) else {
            return Err(format!(
                "deny.toml:{}: malformed advisory ignore entry",
                index + 1
            ));
        };
        if !id.starts_with("RUSTSEC-") {
            continue;
        }
        checked += 1;

        let Some(marker_start) = trimmed.find(EXPIRY_MARKER) else {
            return Err(format!(
                "deny.toml:{}: advisory {id} is missing an `{EXPIRY_MARKER} YYYY-MM-DD` expiry",
                index + 1
            ));
        };
        let Some(expiry) = trimmed
            .get(marker_start + EXPIRY_MARKER.len()..)
            .map(str::trim)
        else {
            return Err(format!(
                "deny.toml:{}: advisory {id} has an invalid expiry",
                index + 1
            ));
        };
        if !is_iso_date(expiry) {
            return Err(format!(
                "deny.toml:{}: advisory {id} has invalid expiry `{expiry}`",
                index + 1
            ));
        }
        if expiry <= today {
            return Err(format!(
                "deny.toml:{}: advisory {id} expiry `{expiry}` is not after today `{today}`",
                index + 1
            ));
        }
    }

    if checked == 0 {
        return Err("deny.toml: [advisories].ignore contains no RUSTSEC entries".to_string());
    }
    Ok(())
}

fn is_iso_date(value: &str) -> bool {
    let bytes = value.as_bytes();
    if bytes.len() != 10 || bytes.get(4) != Some(&b'-') || bytes.get(7) != Some(&b'-') {
        return false;
    }
    let Some(year) = parse_digits(bytes, 0, 4) else {
        return false;
    };
    let Some(month) = parse_digits(bytes, 5, 7) else {
        return false;
    };
    let Some(day) = parse_digits(bytes, 8, 10) else {
        return false;
    };
    if year == 0 {
        return false;
    }
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 if is_leap_year(year) => 29,
        2 => 28,
        _ => return false,
    };
    (1..=days_in_month).contains(&day)
}

fn is_leap_year(year: u16) -> bool {
    year.is_multiple_of(400) || (year.is_multiple_of(4) && !year.is_multiple_of(100))
}

fn parse_digits(bytes: &[u8], start: usize, end: usize) -> Option<u16> {
    let mut value = 0u16;
    for &byte in bytes.get(start..end)? {
        if !byte.is_ascii_digit() {
            return None;
        }
        value = value * 10 + u16::from(byte - b'0');
    }
    Some(value)
}

pub(super) fn utc_date_string() -> String {
    let days = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs() as i64
        / 86_400;
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_part = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_part + 2) / 5 + 1;
    let month = month_part + if month_part < 10 { 3 } else { -9 };
    let year = year + if month <= 2 { 1 } else { 0 };
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};

    use super::{
        check_dependency_receipt_bound_files, check_dependency_suppression_expiry,
        check_dependency_suppression_expiry_text, check_post_0_11_dependency_defer_tracking,
        check_post_0_11_dependency_defer_tracking_text,
    };

    #[test]
    fn checks_a_real_policy_file_using_the_current_utc_date() {
        let path = std::env::temp_dir().join(format!(
            "ripr-dependency-expiry-{}.toml",
            std::process::id()
        ));
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 9999-12-31\n]\n";
        let write_result = fs::write(&path, text);
        assert!(
            write_result.is_ok(),
            "failed to write test policy: {write_result:?}"
        );

        let result = check_dependency_suppression_expiry(&path);
        let remove_result = fs::remove_file(&path);
        assert!(
            remove_result.is_ok(),
            "failed to remove test policy: {remove_result:?}"
        );
        assert!(result.is_ok(), "real policy check failed: {result:?}");
    }

    #[test]
    fn reports_a_missing_policy_file() {
        let path = std::env::temp_dir().join(format!(
            "ripr-dependency-expiry-missing-{}.toml",
            std::process::id()
        ));
        let _ = fs::remove_file(&path);
        let result = check_dependency_suppression_expiry(Path::new(&path));
        assert!(result.is_err());
    }

    #[test]
    fn rejects_a_malformed_advisory_entry() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-07-28");
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("malformed"))
        );
    }

    #[test]
    fn rejects_an_invalid_expiry_date() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2026-13-01\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-07-28");
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("invalid expiry"))
        );
    }

    #[test]
    fn rejects_a_short_expiry_date() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2026-07\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-07-28");
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("invalid expiry"))
        );
    }

    #[test]
    fn rejects_a_literal_string_without_expiry() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2026-10-01\n  'RUSTSEC-2025-0002'\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-07-28");
        assert!(result.err().is_some_and(
            |message| message.contains("RUSTSEC-2025-0002") && message.contains("missing")
        ));
    }

    #[test]
    fn closes_ignore_array_with_trailing_comment() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2026-10-01\n] # keep this list bounded\n";
        assert!(matches!(
            check_dependency_suppression_expiry_text(text, "2026-07-28"),
            Ok(())
        ));
    }

    #[test]
    fn rejects_an_impossible_calendar_date() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2026-02-31\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-01-01");
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("invalid expiry"))
        );
    }

    #[test]
    fn accepts_a_leap_year_expiry_date() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2028-02-29\n]\n";
        assert!(matches!(
            check_dependency_suppression_expiry_text(text, "2026-01-01"),
            Ok(())
        ));
    }

    #[test]
    fn rejects_expiry_with_trailing_text() {
        let text =
            "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2026-10-01 review\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-07-28");
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("invalid expiry"))
        );
    }

    #[test]
    fn rejects_an_ignore_list_without_rustsec_entries() {
        let text = "[advisories]\nignore = [\n  \"other-advisory\"\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-07-28");
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("contains no RUSTSEC entries"))
        );
    }

    #[test]
    fn accepts_future_expiry_for_each_advisory() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2026-10-01\n]\n";
        assert!(matches!(
            check_dependency_suppression_expiry_text(text, "2026-07-28"),
            Ok(())
        ));
    }

    #[test]
    fn rejects_advisory_without_expiry() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\"\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-07-28");
        assert!(result.is_err());
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("missing"))
        );
    }

    #[test]
    fn rejects_expired_advisory() {
        let text = "[advisories]\nignore = [\n  \"RUSTSEC-2025-0001\", # expires: 2026-07-28\n]\n";
        let result = check_dependency_suppression_expiry_text(text, "2026-07-28");
        assert!(result.is_err());
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("not after today"))
        );
    }

    #[test]
    fn post_0_11_defer_tracker_is_present_in_the_release_receipt() {
        let receipt = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("docs/releases/0.11.0-dependency-graphs.md");
        let result = check_post_0_11_dependency_defer_tracking(&receipt);
        assert!(
            result.is_ok(),
            "post-0.11 defer tracker check failed: {result:?}"
        );
    }

    #[test]
    fn post_0_11_defer_tracker_requires_owner_and_linked_revisit() {
        let text = concat!(
            "safe_defer_post_0_11\n",
            "Post-0.11 dependency refresh tracker (#5084)\n",
            "Owner issue: #9999\n",
            "Linked revisit: #3811\n",
            "Revisit trigger:\n",
            "`oxc_*`\n",
            "`sha2`\n",
        );
        let result = check_post_0_11_dependency_defer_tracking_text(text, Path::new("fixture.md"));
        assert!(result.is_err());
        assert!(
            result
                .err()
                .is_some_and(|message| message.contains("Owner issue:"))
        );
    }

    /// A receipt that records the digests of the files as they stand.
    fn bound_file_fixture(name: &str) -> Result<PathBuf, String> {
        let root =
            std::env::temp_dir().join(format!("ripr-bound-files-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("crates/ripr")).map_err(|error| error.to_string())?;
        fs::write(root.join("Cargo.toml"), "workspace\n").map_err(|error| error.to_string())?;
        fs::write(root.join("crates/ripr/Cargo.toml"), "package\n")
            .map_err(|error| error.to_string())?;
        fs::write(root.join("Cargo.lock"), "lock\n").map_err(|error| error.to_string())?;

        let mut text =
            String::from("# receipt\n\n## Bound files\n\n| File | SHA-256 |\n|---|---|\n");
        for file in ["Cargo.toml", "crates/ripr/Cargo.toml", "Cargo.lock"] {
            let bytes = fs::read(root.join(file)).map_err(|error| error.to_string())?;
            text.push_str(&format!(
                "| `{file}` | `{}` |\n",
                crate::blind_journey::sha256_hex(&bytes)
            ));
        }
        text.push_str(
            "\nCheck with `sha256sum` on the three paths above.\n\n## Cargo graph\n\nbody\n",
        );
        fs::write(root.join("receipt.md"), text).map_err(|error| error.to_string())?;
        Ok(root)
    }

    #[test]
    fn bound_file_digests_that_still_match_are_accepted() -> Result<(), String> {
        let root = bound_file_fixture("match")?;
        let result = check_dependency_receipt_bound_files(&root.join("receipt.md"), &root);
        let _ = fs::remove_dir_all(&root);
        result
    }

    /// The receipt's own claim: any later change to a bound file invalidates it.
    /// Before this reader existed nothing recomputed the digests, so a receipt
    /// whose every bound file had moved on still passed.
    #[test]
    fn a_changed_bound_file_invalidates_the_receipt_and_is_named() -> Result<(), String> {
        let root = bound_file_fixture("drift")?;
        fs::write(root.join("Cargo.lock"), "moved on\n").map_err(|error| error.to_string())?;
        let result = check_dependency_receipt_bound_files(&root.join("receipt.md"), &root);
        let _ = fs::remove_dir_all(&root);
        let error = result
            .err()
            .ok_or("a changed bound file must invalidate the receipt")?;
        assert!(error.contains("Cargo.lock"), "{error}");
        assert!(!error.contains("crates/ripr/Cargo.toml"), "{error}");
        Ok(())
    }

    #[test]
    fn a_bound_file_that_no_longer_exists_is_named() -> Result<(), String> {
        let root = bound_file_fixture("missing")?;
        fs::remove_file(root.join("Cargo.toml")).map_err(|error| error.to_string())?;
        let result = check_dependency_receipt_bound_files(&root.join("receipt.md"), &root);
        let _ = fs::remove_dir_all(&root);
        let error = result
            .err()
            .ok_or("a bound file that is gone must invalidate the receipt")?;
        assert!(error.contains("Cargo.toml"), "{error}");
        Ok(())
    }

    #[test]
    fn a_receipt_without_a_bound_file_table_is_refused() -> Result<(), String> {
        let root = bound_file_fixture("no-table")?;
        fs::write(root.join("receipt.md"), "# receipt\n\n## Proof\n\nbody\n")
            .map_err(|error| error.to_string())?;
        let result = check_dependency_receipt_bound_files(&root.join("receipt.md"), &root);
        let _ = fs::remove_dir_all(&root);
        let error = result
            .err()
            .ok_or("a receipt that binds nothing must be refused")?;
        assert!(error.contains("Bound files"), "{error}");
        Ok(())
    }
}
