#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn input(manifest_text: Option<Result<&str, &str>>) -> SuppressionHealthInput {
    SuppressionHealthInput {
        root: ".".to_string(),
        generated_at: "unix_ms:1".to_string(),
        today: "2026-05-12".to_string(),
        manifest_path: ".ripr/suppressions.toml".to_string(),
        manifest_text: manifest_text
            .map(|result| result.map(str::to_string).map_err(str::to_string)),
    }
}

#[test]
fn missing_manifest_is_healthy_no_suppressions() {
    let report = build_suppression_health_report(input(None));
    assert_eq!(report.status, "no_suppressions");
    assert_eq!(report.summary.suppressions, 0);
    assert!(report.findings.is_empty());
    let md = render_suppression_health_markdown(&report);
    assert!(md.contains("no durable suppressions"));
    assert_eq!(suppression_health_status(&report), "no_suppressions");
}

#[test]
fn unreadable_manifest_is_config_error() {
    let report = build_suppression_health_report(input(Some(Err("read failed"))));
    assert_eq!(report.status, "config_error");
    assert_eq!(report.summary.config_errors, 1);
    assert_eq!(report.findings[0].kind, "manifest_unreadable");
}

#[test]
fn empty_present_manifest_is_no_suppressions_with_warning() {
    let report = build_suppression_health_report(input(Some(Ok("schema_version = 1\n"))));
    assert_eq!(report.status, "no_suppressions");
    assert_eq!(report.warnings.len(), 1);
    let md = render_suppression_health_markdown(&report);
    assert!(md.contains("suppression manifest is present but contains no entries"));
}

#[test]
fn complete_manifest_is_healthy_and_keeps_visibility() -> Result<(), String> {
    let mut fixture = input(Some(Ok(r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:src/pricing.rs:88:predicate"
owner = "billing"
reason = "accepted durable policy exception"
scope = "seam:pricing::threshold"
created_at = "2026-01-01"
last_seen = "2026-05-01"
review_by = "2026-12-01"
expected_visibility = "suppressed_visible"
static_class = "weakly_exposed"
language = "rust"
"#)));
    fixture.today = "2026-12-01".to_string();
    let report = build_suppression_health_report(fixture.clone());
    assert_eq!(report.status, "healthy");
    assert_eq!(report.summary.suppressions, 1);
    assert_eq!(report.summary.healthy, 1);
    assert!(report.records[0].still_visible);
    let rendered = render_suppression_health_json(&report)?;
    assert!(rendered.contains("\"kind\": \"suppression_health\""));
    assert!(rendered.contains("\"still_visible\": true"));
    fixture.today = "2026-12-02".to_string();
    let overdue = build_suppression_health_report(fixture);
    assert_eq!(overdue.status, "warning");
    assert_eq!(overdue.summary.stale, 1);
    let record = &overdue.records[0];
    assert_eq!(record.identity, "probe:src/pricing.rs:88:predicate");
    assert!(record.still_visible);
    assert_eq!(record.findings.len(), 1);
    let finding = &record.findings[0];
    assert_eq!(finding.kind, "stale_suppression");
    assert_eq!(finding.message, "suppression review_by date is in the past");
    Ok(())
}

#[test]
fn metadata_gaps_are_advisory_warnings() -> Result<(), String> {
    let report = build_suppression_health_report(input(Some(Ok(r#"schema_version = 1

[[suppressions]]
kind = "test_efficiency"
test = "cli_prints_help"
owner = "devtools"
reason = "temporary smoke exception"
"#))));
    assert_eq!(report.status, "warning");
    assert_eq!(report.summary.missing_scope, 1);
    assert_eq!(report.summary.missing_created_at, 1);
    assert_eq!(report.summary.missing_last_seen, 1);
    assert_eq!(report.summary.missing_review_by_or_expires, 1);
    assert_eq!(report.summary.missing_expected_visibility, 1);
    assert_eq!(report.summary.missing_static_class, 0);
    assert_eq!(report.summary.overbroad_scope, 1);
    let rendered = render_suppression_health_json(&report)?;
    assert!(rendered.contains("\"overbroad_scope\": 1"));
    assert!(rendered.contains("suppression is missing reviewed scope metadata"));
    let md = render_suppression_health_markdown(&report);
    assert!(md.contains("missing_scope"));
    assert!(md.contains("overbroad_scope"));
    Ok(())
}

#[test]
fn stale_and_preview_label_gaps_are_flagged() {
    let report = build_suppression_health_report(input(Some(Ok(r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:app.ts:10:branch"
owner = "frontend"
reason = "preview adapter false positive under review"
scope = "seam:frontend"
created_at = "2026-01-01"
last_seen = "2026-05-01"
expires = "2026-02-01"
review_by = "2026-01-31"
expected_visibility = "suppressed_visible"
static_class = "weakly_exposed"
language = "typescript"
"#))));
    assert_eq!(report.status, "warning");
    assert_eq!(report.summary.stale, 2);
    assert_eq!(report.summary.preview_without_preview_label, 1);
}

#[test]
fn path_scoped_test_efficiency_suppression_can_be_healthy() {
    let report = build_suppression_health_report(input(Some(Ok(r#"schema_version = 1

[[suppressions]]
kind = "test_efficiency"
test = "cli_prints_help"
path = "tests/cli.rs"
owner = "devtools"
reason = "accepted durable policy exception"
scope = "test:tests/cli.rs::cli_prints_help"
created_at = "2026-01-01"
last_seen = "2026-05-01"
review_by = "2026-12-01"
expected_visibility = "suppressed_visible"
language = "rust"
"#))));
    assert_eq!(report.status, "healthy");
    assert_eq!(report.records[0].identity, "cli_prints_help@tests/cli.rs");
    let md = render_suppression_health_markdown(&report);
    assert!(md.contains("cli_prints_help@tests/cli.rs"));
}

#[test]
fn explicit_broad_scope_is_flagged() {
    let report = build_suppression_health_report(input(Some(Ok(r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:src/lib.rs:1:predicate"
owner = "team"
reason = "repo-wide exception under review"
scope = "repo"
created_at = "2026-01-01"
last_seen = "2026-05-01"
review_by = "2026-12-01"
expected_visibility = "suppressed_visible"
static_class = "weakly_exposed"
language = "rust"
"#))));
    assert_eq!(report.status, "warning");
    assert_eq!(report.summary.overbroad_scope, 1);
    assert_eq!(report.records[0].findings[0].kind, "overbroad_scope");
}

#[test]
fn parser_violations_are_config_errors_with_policy_kinds() {
    let report = build_suppression_health_report(input(Some(Ok(r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:src/lib.rs:1:predicate"
reason = "missing owner"

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:src/lib.rs:2:predicate"
owner = "team"

[[suppressions]]
kind = "wishful"
owner = "team"
reason = "bad selector"

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:src/lib.rs:3:predicate"
owner = "team"
reason = "bad date"
created_at = "2026/01/01"
"#))));
    assert_eq!(report.status, "config_error");
    assert_eq!(report.summary.missing_owner, 1);
    assert_eq!(report.summary.missing_reason, 1);
    assert_eq!(report.summary.unknown_selector, 1);
    assert!(report.summary.config_errors >= 4);
    assert!(
        report
            .findings
            .iter()
            .any(|finding| finding.kind == "config_error")
    );
}

#[test]
fn repository_text_cannot_render_links_or_split_the_table() {
    // #17514: identity, owner and reason come from the repository's
    // suppression manifest, and `--out-md` is meant to be pasted or rendered.
    let report = build_suppression_health_report(input(Some(Ok(r#"schema_version = 1

[[suppressions]]
kind = "test_efficiency"
test = "t`|`[pwn](https://evil.example)"
path = "tests/cli.rs"
owner = "[owner](https://evil.example) | extra"
reason = "accepted durable policy exception"
scope = "test:tests/cli.rs::t"
created_at = "2026-01-01"
last_seen = "2026-05-01"
review_by = "2026-12-01"
expected_visibility = "suppressed_visible"
language = "rust"
"#))));
    let md = render_suppression_health_markdown(&report);
    let row = md
        .lines()
        .find(|line| line.contains("evil.example") && line.starts_with('|'))
        .unwrap_or_default();
    assert!(!row.is_empty(), "the record row must render:\n{md}");
    assert!(
        !row.contains("[owner](") && row.contains("\\[owner\\]"),
        "owner must render literally, not as a link: {row}"
    );
    assert!(
        row.contains("``"),
        "an identity holding a backtick must sit in a longer code fence: {row}"
    );
    let unescaped_pipes = row
        .char_indices()
        .filter(|(index, ch)| *ch == '|' && (*index == 0 || !row[..*index].ends_with('\\')))
        .count();
    assert_eq!(
        unescaped_pipes, 7,
        "six columns need seven column bars: {row}"
    );
}
