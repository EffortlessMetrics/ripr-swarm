#![cfg(not(ripr_lib_test_skip = "output"))]
use std::path::Path;

use super::{
    CheckSuppressionCandidate, SUPPRESSIONS_PATH, SuppressionApplication, SuppressionEntry,
    SuppressionKind, apply_check_suppressions, apply_exposure_suppressions,
    apply_test_efficiency_suppressions, current_iso_date, days_to_civil_date, is_expired,
    is_iso_date, load_check_suppression_policy, load_check_suppression_policy_on,
    native_separators_to_slash, owner_function_of, parse_suppressions_manifest, path_glob_matches,
    root_relative_finding_path,
};

/// #16271: only the platform separator becomes `/`. On Unix a literal
/// backslash stays part of the file name, so a directory glob cannot
/// reach a sibling file whose name contains one; on Windows both
/// spellings are the same directory separator.
#[test]
fn candidate_paths_keep_a_unix_literal_backslash() {
    assert_eq!(
        native_separators_to_slash("src\\a\\b.rs", '\\'),
        "src/a/b.rs"
    );
    // Windows `--root .` display: the separator is rewritten before the
    // `./` trim, so an exact `path` + `function` entry still matches.
    assert_eq!(
        native_separators_to_slash(".\\src\\lib.rs", '\\'),
        "src/lib.rs"
    );
    assert_eq!(
        native_separators_to_slash("./src/lib.rs", '/'),
        "src/lib.rs"
    );
    assert_eq!(
        native_separators_to_slash("src/a\\b.rs", '/'),
        "src/a\\b.rs"
    );
    assert!(!path_glob_matches(
        "src/a/**",
        &native_separators_to_slash("src/a\\b.rs", '/')
    ));
    assert!(path_glob_matches(
        "src/a/**",
        &native_separators_to_slash("src/a/b.rs", '/')
    ));
    if std::path::MAIN_SEPARATOR == '/' {
        let root = Path::new("repo");
        assert_eq!(
            root_relative_finding_path(root, Path::new("repo/src/a\\b.rs")),
            "src/a\\b.rs"
        );
        assert_eq!(
            root_relative_finding_path(root, Path::new("./src/a/b.rs")),
            "src/a/b.rs"
        );
    }
}

#[test]
fn parse_accepts_well_formed_manifest_with_both_kinds() {
    let text = r#"
schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:src/pricing.rs:88:predicate"
reason = "Covered by integration test."
owner = "billing"
expires = "2026-09-01"
scope = "seam:pricing::threshold"
created_at = "2026-01-01"
last_seen = "2026-05-01"
review_by = "2026-12-01"
expected_visibility = "suppressed_visible"
static_class = "weakly_exposed"
language = "typescript"
language_status = "preview"

[[suppressions]]
kind = "test_efficiency"
test = "cli_prints_help"
path = "tests/cli.rs"
reason = "Intentionally broad CLI smoke."
owner = "devtools"
"#;
    let (entries, violations) = parse_suppressions_manifest(text);
    assert!(
        violations.is_empty(),
        "unexpected violations: {violations:?}"
    );
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[0].kind, SuppressionKind::ExposureGap);
    assert_eq!(
        entries[0].finding_id.as_deref(),
        Some("probe:src/pricing.rs:88:predicate")
    );
    assert_eq!(entries[0].expires.as_deref(), Some("2026-09-01"));
    assert_eq!(entries[1].kind, SuppressionKind::TestEfficiency);
    assert_eq!(entries[1].test.as_deref(), Some("cli_prints_help"));
    assert_eq!(entries[1].path.as_deref(), Some("tests/cli.rs"));
    assert_eq!(entries[0].scope.as_deref(), Some("seam:pricing::threshold"));
    assert_eq!(entries[0].created_at.as_deref(), Some("2026-01-01"));
    assert_eq!(entries[0].last_seen.as_deref(), Some("2026-05-01"));
    assert_eq!(entries[0].review_by.as_deref(), Some("2026-12-01"));
    assert_eq!(
        entries[0].expected_visibility.as_deref(),
        Some("suppressed_visible")
    );
    assert_eq!(entries[0].static_class.as_deref(), Some("weakly_exposed"));
    assert_eq!(entries[0].language.as_deref(), Some("typescript"));
    assert_eq!(entries[0].language_status.as_deref(), Some("preview"));
}

#[test]
fn parse_requires_schema_version() {
    let text = r#"
[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
reason = "y"
owner = "z"
"#;
    let (_, violations) = parse_suppressions_manifest(text);
    assert!(violations.iter().any(|v| v.contains("schema_version = 1")));
}

#[test]
fn parse_requires_kind_owner_reason() {
    let cases = [
        (
            r#"schema_version = 1

[[suppressions]]
finding_id = "probe:x"
owner = "z"
reason = "y"
"#,
            "missing required `kind`",
        ),
        (
            r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
reason = "y"
"#,
            "missing required `owner`",
        ),
        (
            r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
owner = "z"
"#,
            "missing required `reason`",
        ),
    ];
    for (text, fragment) in cases {
        let (_, violations) = parse_suppressions_manifest(text);
        assert!(
            violations.iter().any(|v| v.contains(fragment)),
            "expected `{fragment}` violation for: {text}\nviolations: {violations:?}"
        );
    }
}

#[test]
fn parse_rejects_unknown_kind() {
    let text = r#"schema_version = 1

[[suppressions]]
kind = "wishful"
finding_id = "probe:x"
owner = "z"
reason = "y"
"#;
    let (_, violations) = parse_suppressions_manifest(text);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("unsupported kind `wishful`"))
    );
}

#[test]
fn parse_rejects_unknown_top_level_or_block_field() {
    let text = r#"schema_version = 1
priority = "high"

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
owner = "z"
reason = "y"
priority = "high"
"#;
    let (_, violations) = parse_suppressions_manifest(text);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("unsupported top-level field `priority`"))
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("unsupported `[[suppressions]]` field `priority`"))
    );
}

#[test]
fn parse_rejects_blank_owner_or_reason() {
    let text = r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
owner = "   "
reason = "  "
"#;
    let (_, violations) = parse_suppressions_manifest(text);
    assert!(violations.iter().any(|v| v.contains("`owner` is blank")));
    assert!(violations.iter().any(|v| v.contains("`reason` is blank")));
}

#[test]
fn parse_rejects_kind_field_mismatches() {
    let exposure_with_test = r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
test = "x"
owner = "z"
reason = "y"
"#;
    let (_, violations) = parse_suppressions_manifest(exposure_with_test);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("`kind = \"exposure_gap\"` requires `finding_id`"))
            || violations
                .iter()
                .any(|v| v.contains("does not accept `test`"))
    );

    let test_with_finding_id = r#"schema_version = 1

[[suppressions]]
kind = "test_efficiency"
finding_id = "probe:x"
test = "x"
owner = "z"
reason = "y"
"#;
    let (_, violations) = parse_suppressions_manifest(test_with_finding_id);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("does not accept `finding_id`"))
    );
}

#[test]
fn parse_rejects_absolute_or_backslash_path() {
    let abs = r#"schema_version = 1

[[suppressions]]
kind = "test_efficiency"
test = "x"
path = "/abs/path.rs"
owner = "z"
reason = "y"
"#;
    let (_, violations) = parse_suppressions_manifest(abs);
    assert!(violations.iter().any(|v| v.contains("is absolute")));

    let drive = "Z";
    let sep = ":/";
    let win = format!(
        r#"schema_version = 1

[[suppressions]]
kind = "test_efficiency"
test = "x"
path = "{drive}{sep}abs/path.rs"
owner = "z"
reason = "y"
"#
    );
    let (_, violations) = parse_suppressions_manifest(&win);
    assert!(violations.iter().any(|v| v.contains("is absolute")));

    let backslash = r#"schema_version = 1

[[suppressions]]
kind = "test_efficiency"
test = "x"
path = "tests\\cli.rs"
owner = "z"
reason = "y"
"#;
    let (_, violations) = parse_suppressions_manifest(backslash);
    assert!(violations.iter().any(|v| v.contains("backslashes")));
}

#[test]
fn parse_rejects_invalid_expires_format() {
    let text = r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
owner = "z"
reason = "y"
expires = "Sept 1, 2026"
"#;
    let (_, violations) = parse_suppressions_manifest(text);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("not in YYYY-MM-DD format"))
    );
}

#[test]
fn parse_rejects_invalid_policy_date_formats() {
    let text = r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
owner = "z"
reason = "y"
created_at = "2026/01/01"
last_seen = "2026/02/01"
review_by = "2026/03/01"
"#;
    let (_, violations) = parse_suppressions_manifest(text);
    assert!(violations.iter().any(|v| v.contains("`created_at`")));
    assert!(violations.iter().any(|v| v.contains("`last_seen`")));
    assert!(violations.iter().any(|v| v.contains("`review_by`")));
}

#[test]
fn parse_rejects_duplicate_selectors() {
    let text = r#"schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
owner = "z"
reason = "first"

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:x"
owner = "z"
reason = "second"

[[suppressions]]
kind = "test_efficiency"
test = "alpha"
path = "tests/a.rs"
owner = "z"
reason = "first"

[[suppressions]]
kind = "test_efficiency"
test = "alpha"
path = "tests/a.rs"
owner = "z"
reason = "second"
"#;
    let (_, violations) = parse_suppressions_manifest(text);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("duplicate selector finding_id `probe:x`"))
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains("duplicate selector `alpha` at `tests/a.rs`"))
    );
}

#[test]
fn is_iso_date_validates_format_and_ranges() {
    assert!(is_iso_date("2026-09-01"));
    assert!(is_iso_date("2025-12-31"));
    assert!(!is_iso_date("2026/09/01"));
    assert!(!is_iso_date("26-09-01"));
    assert!(!is_iso_date("2026-13-01"));
    assert!(!is_iso_date("2026-09-32"));
    assert!(!is_iso_date(""));
    // #20604: the day must exist in its month.
    assert!(is_iso_date("2028-02-29"));
    assert!(is_iso_date("2000-02-29"));
    assert!(!is_iso_date("2027-02-29"));
    assert!(!is_iso_date("1900-02-29"));
    assert!(!is_iso_date("2027-02-30"));
    assert!(!is_iso_date("2027-04-31"));
    assert!(!is_iso_date("2027-00-10"));
    assert!(!is_iso_date("2027-01-00"));
    assert!(!is_iso_date("2027-+1-10"));
}

#[test]
fn iso_date_problem_tells_a_missing_day_from_a_wrong_shape() {
    use super::iso_date_problem;
    assert_eq!(
        iso_date_problem("2027-02-30"),
        "is not a calendar date: February 2027 has 28 days"
    );
    assert_eq!(
        iso_date_problem("2028-02-30"),
        "is not a calendar date: February 2028 has 29 days"
    );
    assert_eq!(
        iso_date_problem("2027-04-31"),
        "is not a calendar date: April 2027 has 30 days"
    );
    for shape in ["2027-13-45", "2027-2-3", "soon", "2027-01-32", "2027-01-00"] {
        assert_eq!(
            iso_date_problem(shape),
            "is not in YYYY-MM-DD format",
            "{shape}"
        );
    }
}

#[test]
fn is_expired_compares_lexicographically_and_treats_none_as_active() {
    assert!(!is_expired(None, "2026-05-03"));
    assert!(!is_expired(Some("2026-09-01"), "2026-05-03"));
    assert!(!is_expired(Some("2026-05-03"), "2026-05-03"));
    assert!(is_expired(Some("2025-12-31"), "2026-05-03"));
    assert!(is_expired(Some("2026-04-30"), "2026-05-03"));
}

#[test]
fn days_to_civil_date_round_trips_known_anchors() {
    // 1970-01-01 is day 0.
    assert_eq!(days_to_civil_date(0), (1970, 1, 1));
    // 2000-01-01 is day 10957 (well-known anchor).
    assert_eq!(days_to_civil_date(10957), (2000, 1, 1));
    // 2026-05-03 is day 20576 (today's anchor for this PR).
    assert_eq!(days_to_civil_date(20576), (2026, 5, 3));
    assert_eq!(days_to_civil_date(20577), (2026, 5, 4));
}

#[test]
fn current_iso_date_returns_yyyy_mm_dd_format() {
    let today = current_iso_date();
    assert!(is_iso_date(&today), "current_iso_date returned `{today}`");
}

fn exposure_entry(finding_id: &str, expires: Option<&str>, block_line: usize) -> SuppressionEntry {
    SuppressionEntry {
        kind: SuppressionKind::ExposureGap,
        finding_id: Some(finding_id.to_string()),
        test: None,
        path: None,
        function: None,
        reason: "stated".to_string(),
        owner: "team".to_string(),
        expires: expires.map(str::to_string),
        scope: None,
        created_at: None,
        last_seen: None,
        review_by: None,
        expected_visibility: None,
        static_class: None,
        language: None,
        language_status: None,
        block_line,
    }
}

fn test_efficiency_entry(
    test: &str,
    path: Option<&str>,
    expires: Option<&str>,
    block_line: usize,
) -> SuppressionEntry {
    SuppressionEntry {
        kind: SuppressionKind::TestEfficiency,
        finding_id: None,
        test: Some(test.to_string()),
        path: path.map(str::to_string),
        function: None,
        reason: "stated".to_string(),
        owner: "team".to_string(),
        expires: expires.map(str::to_string),
        scope: None,
        created_at: None,
        last_seen: None,
        review_by: None,
        expected_visibility: None,
        static_class: None,
        language: None,
        language_status: None,
        block_line,
    }
}

#[test]
fn apply_exposure_suppressions_moves_matched_findings_into_suppressed_set() {
    let candidates = vec![
        "probe:a".to_string(),
        "probe:b".to_string(),
        "probe:c".to_string(),
    ];
    let suppressions = vec![
        exposure_entry("probe:a", None, 10),
        exposure_entry("probe:c", Some("2099-01-01"), 20),
    ];
    let app = apply_exposure_suppressions(&candidates, &suppressions, "2026-05-03");

    assert!(app.suppressed_findings.contains("probe:a"));
    assert!(app.suppressed_findings.contains("probe:c"));
    assert!(!app.suppressed_findings.contains("probe:b"));
    assert!(app.warnings.is_empty());
}

#[test]
fn apply_exposure_suppressions_warns_on_expired_and_unmatched_selectors() {
    let candidates = vec!["probe:a".to_string()];
    let suppressions = vec![
        // Expired — must NOT apply, must surface as warning.
        exposure_entry("probe:a", Some("2025-01-01"), 10),
        // Unmatched — must surface as warning.
        exposure_entry("probe:does_not_exist", Some("2099-01-01"), 20),
    ];
    let app = apply_exposure_suppressions(&candidates, &suppressions, "2026-05-03");

    assert!(
        app.suppressed_findings.is_empty(),
        "expired and unmatched suppressions must not apply"
    );
    assert_eq!(app.warnings.len(), 2);
    assert!(
        app.warnings
            .iter()
            .any(|w| w.contains("expired") && w.contains("probe:a"))
    );
    assert!(
        app.warnings
            .iter()
            .any(|w| w.contains("did not match") && w.contains("probe:does_not_exist"))
    );
}

#[test]
fn apply_test_efficiency_suppressions_matches_by_test_or_test_and_path() {
    let candidates = vec![
        ("test_alpha".to_string(), "tests/a.rs".to_string()),
        ("test_alpha".to_string(), "tests/b.rs".to_string()),
        ("test_beta".to_string(), "tests/c.rs".to_string()),
    ];
    let suppressions = vec![
        // Matches both alpha entries (no path narrowing).
        test_efficiency_entry("test_alpha", None, None, 10),
    ];
    let app = apply_test_efficiency_suppressions(&candidates, &suppressions, "2026-05-03");
    assert_eq!(app.suppressed_tests.len(), 2);
    assert!(app.warnings.is_empty());

    let suppressions_with_path = vec![test_efficiency_entry(
        "test_alpha",
        Some("tests/a.rs"),
        None,
        10,
    )];
    let app =
        apply_test_efficiency_suppressions(&candidates, &suppressions_with_path, "2026-05-03");
    assert_eq!(app.suppressed_tests.len(), 1);
}

#[test]
fn apply_test_efficiency_suppressions_surfaces_unmatched_and_expired_warnings() {
    let candidates = vec![("test_alpha".to_string(), "tests/a.rs".to_string())];
    let suppressions = vec![
        test_efficiency_entry("test_does_not_exist", None, Some("2099-01-01"), 10),
        test_efficiency_entry("test_alpha", None, Some("2025-01-01"), 20),
    ];
    let app = apply_test_efficiency_suppressions(&candidates, &suppressions, "2026-05-03");

    assert!(app.suppressed_tests.is_empty());
    assert_eq!(app.warnings.len(), 2);
    assert!(app.warnings.iter().any(|w| w.contains("did not match")));
    assert!(app.warnings.iter().any(|w| w.contains("expired")));
}

#[test]
fn suppressions_path_constant_matches_expected_layout() {
    assert_eq!(SUPPRESSIONS_PATH, ".ripr/suppressions.toml");
}

#[test]
fn application_has_default_constructor() {
    let app = SuppressionApplication::default();
    assert!(app.suppressed_findings.is_empty());
    assert!(app.suppressed_tests.is_empty());
    assert!(app.warnings.is_empty());
}

// ── `--suppression-policy` check-application substrate (#1441) ──

#[test]
fn exposure_class_labels_match_domain_contract() {
    use crate::domain::ExposureClass;
    let classes = [
        ExposureClass::Exposed,
        ExposureClass::WeaklyExposed,
        ExposureClass::ReachableUnrevealed,
        ExposureClass::NoStaticPath,
        ExposureClass::InfectionUnknown,
        ExposureClass::PropagationUnknown,
        ExposureClass::StaticUnknown,
    ];
    let labels: Vec<&str> = classes.iter().map(|class| class.as_str()).collect();
    assert_eq!(labels, super::EXPOSURE_CLASS_LABELS);
}

#[test]
fn path_glob_matches_supports_star_double_star_and_question() {
    // `**` spans zero or more segments.
    assert!(path_glob_matches("docs/**", "docs/status/gen.md"));
    assert!(path_glob_matches("docs/**", "docs"));
    assert!(path_glob_matches("**/gen.rs", "a/b/gen.rs"));
    assert!(path_glob_matches("src/**/tests.rs", "src/tests.rs"));
    // `*` stays within one segment.
    assert!(path_glob_matches("src/*.rs", "src/lib.rs"));
    assert!(!path_glob_matches("src/*.rs", "src/nested/lib.rs"));
    // `?` matches exactly one character.
    assert!(path_glob_matches("src/li?.rs", "src/lib.rs"));
    assert!(!path_glob_matches("src/li?.rs", "src/line.rs"));
    // Exact patterns match only the exact path.
    assert!(path_glob_matches("src/lib.rs", "src/lib.rs"));
    assert!(!path_glob_matches("src/lib.rs", "src/lib.rs.bak"));
    assert!(!path_glob_matches("src", "src/lib.rs"));
    // Leading `./` is ignored on both sides.
    assert!(path_glob_matches("./src/*.rs", "src/lib.rs"));
    assert!(path_glob_matches("src/*.rs", "./src/lib.rs"));
}

#[test]
fn path_glob_matches_pathological_star_pattern_without_backtracking_blowup() {
    // Observe both matcher loops through the public suppression wrapper.
    // Doubling both dimensions permits quadratic (4x) transition growth;
    // the counter excludes normalization/allocation and elapsed time.
    let steps = |k| {
        crate::analysis::path_glob::matcher_steps(|| {
            let pattern = format!("src/{}b.rs", "*a".repeat(k) + "*");
            let path = format!("src/{}.rs", "a".repeat(2 * k));
            assert!(!path_glob_matches(&pattern, &path));
            let pattern = format!("{}/b.rs", "**/a".repeat(k));
            let path = format!("{}/c.rs", vec!["a"; 2 * k].join("/"));
            assert!(!path_glob_matches(&pattern, &path));
        })
    };
    let (small, large) = (steps(300), steps(600));
    eprintln!("suppression globs: matcher steps {small} -> {large}");
    assert!(small > 0 && large > 0);
    assert!(
        large <= small * 6,
        "suppression globs: matcher steps {small} -> {large}"
    );
}

fn candidate(finding_id: &str, path: &str, class: &str) -> CheckSuppressionCandidate {
    CheckSuppressionCandidate {
        legacy_finding_id: None,
        finding_id: finding_id.to_string(),
        path: path.to_string(),
        class: class.to_string(),
        owner_function: None,
        finding_aliases: Vec::new(),
    }
}

fn candidate_in(
    finding_id: &str,
    path: &str,
    owner_function: Option<&str>,
) -> CheckSuppressionCandidate {
    CheckSuppressionCandidate {
        owner_function: owner_function.map(str::to_string),
        ..candidate(finding_id, path, "weakly_exposed")
    }
}

fn path_selector_entry(
    glob: &str,
    static_class: Option<&str>,
    expires: Option<&str>,
) -> SuppressionEntry {
    SuppressionEntry {
        kind: SuppressionKind::ExposureGap,
        finding_id: None,
        test: None,
        path: Some(glob.to_string()),
        function: None,
        reason: "generated surface".to_string(),
        owner: "repo-owner".to_string(),
        expires: expires.map(str::to_string),
        scope: None,
        created_at: None,
        last_seen: None,
        review_by: None,
        expected_visibility: None,
        static_class: static_class.map(str::to_string),
        language: None,
        language_status: None,
        block_line: 1,
    }
}

#[test]
fn apply_check_suppressions_matches_path_glob_and_narrows_by_class() {
    let candidates = vec![
        candidate("probe:gen_a", "docs/gen/a.rs", "no_static_path"),
        candidate("probe:gen_b", "docs/gen/b.rs", "weakly_exposed"),
        candidate("probe:src", "src/lib.rs", "no_static_path"),
    ];
    let entries = vec![path_selector_entry(
        "docs/gen/**",
        Some("no_static_path"),
        None,
    )];
    let (matched, warnings) = apply_check_suppressions(&candidates, &entries, "2026-05-03");

    assert_eq!(matched.len(), 1);
    assert_eq!(
        matched.get("probe:gen_a").map(String::as_str),
        Some("docs/gen/**")
    );
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
}

#[test]
fn apply_check_suppressions_matches_finding_id_entries_exactly() {
    let candidates = vec![candidate("probe:src", "src/lib.rs", "weakly_exposed")];
    let mut entry = path_selector_entry("unused/**", None, None);
    entry.finding_id = Some("probe:src".to_string());
    entry.path = None;
    let (matched, warnings) = apply_check_suppressions(&candidates, &[entry], "2026-05-03");

    assert_eq!(
        matched.get("probe:src").map(String::as_str),
        Some("probe:src")
    );
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
}

#[test]
fn apply_check_suppressions_names_the_current_id_for_a_0_10_selector() {
    let mut current = candidate(
        "probe:src_lib.rs:predicate:c80557eb",
        "src/lib.rs",
        "weakly_exposed",
    );
    current.legacy_finding_id = Some("probe:src_lib.rs:predicate:8390dd91".to_string());
    let entry = exposure_entry("probe:src_lib.rs:predicate:8390dd91", None, 3);
    let (matched, warnings) = apply_check_suppressions(&[current], &[entry], "2026-05-03");

    // #4736: the 0.10 id still does not suppress (fail closed) ...
    assert!(
        matched.is_empty(),
        "a 0.10 id must not suppress: {matched:?}"
    );
    // ... but the warning names the id to write instead.
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("ripr 0.10 id")
            && warnings[0].contains("finding_id = \"probe:src_lib.rs:predicate:c80557eb\""),
        "{warnings:?}"
    );
}

#[test]
fn apply_check_suppressions_first_matching_entry_names_the_selector() {
    let candidates = vec![candidate("probe:gen", "docs/gen/a.rs", "no_static_path")];
    let entries = vec![
        path_selector_entry("docs/**", None, None),
        path_selector_entry("docs/gen/**", None, None),
    ];
    let (matched, warnings) = apply_check_suppressions(&candidates, &entries, "2026-05-03");

    assert_eq!(
        matched.get("probe:gen").map(String::as_str),
        Some("docs/**"),
        "the first matching entry in file order must win"
    );
    assert!(warnings.is_empty(), "unexpected warnings: {warnings:?}");
}

#[test]
fn apply_check_suppressions_warns_on_expired_and_unmatched_entries() {
    let candidates = vec![candidate("probe:gen", "docs/gen/a.rs", "no_static_path")];
    let entries = vec![
        path_selector_entry("docs/gen/**", None, Some("2025-01-01")),
        path_selector_entry("missing/**", None, None),
    ];
    let (matched, warnings) = apply_check_suppressions(&candidates, &entries, "2026-05-03");

    assert!(
        matched.is_empty(),
        "expired and unmatched entries must not apply"
    );
    assert_eq!(warnings.len(), 2);
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("expired") && w.contains("docs/gen/**"))
    );
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("did not match") && w.contains("missing/**"))
    );
}

#[test]
fn apply_check_suppressions_warns_on_test_efficiency_entries() {
    let candidates = vec![candidate("probe:src", "src/lib.rs", "no_static_path")];
    let te_entries = vec![
        test_efficiency_entry("adds_correctly", Some("src/lib.rs"), None, 10),
        test_efficiency_entry("cli_prints_help", None, None, 20),
    ];
    let (matched, warnings) = apply_check_suppressions(&candidates, &te_entries, "2026-05-03");

    assert!(
        matched.is_empty(),
        "test_efficiency path/test selectors must not suppress check findings: {matched:?}"
    );
    assert_eq!(warnings.len(), 2, "{warnings:?}");
    assert!(
        warnings[0].contains("test_efficiency")
            && warnings[0].contains("`adds_correctly`")
            && warnings[0].contains("at `src/lib.rs`")
            && warnings[0].contains("does not apply to check findings"),
        "{warnings:?}"
    );
    assert!(
        warnings[1].contains("`cli_prints_help`")
            && warnings[1].contains("does not apply to check findings")
            && !warnings[1].contains(" at `"),
        "{warnings:?}"
    );
    assert!(
        warnings.iter().all(|w| !w.contains("did not match")),
        "inapplicable test_efficiency entries must not be reported as unmatched exposure selectors: {warnings:?}"
    );

    let mut mixed = te_entries;
    mixed.push(path_selector_entry("src/lib.rs", None, None));
    let (matched, warnings) = apply_check_suppressions(&candidates, &mixed, "2026-05-03");
    assert_eq!(
        matched.get("probe:src").map(String::as_str),
        Some("src/lib.rs"),
        "exposure_gap selectors must still apply beside ignored test_efficiency entries"
    );
    assert_eq!(warnings.len(), 2, "{warnings:?}");
}

#[test]
fn parse_accepts_exposure_gap_path_glob_selector() {
    let text = r#"
schema_version = 1

[[suppressions]]
kind = "exposure_gap"
path = "docs/gen/**"
static_class = "no_static_path"
reason = "Generated docs are verified by generation checks."
owner = "repo-owner"
"#;
    let (entries, violations) = parse_suppressions_manifest(text);
    assert!(
        violations.is_empty(),
        "unexpected violations: {violations:?}"
    );
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path.as_deref(), Some("docs/gen/**"));
    assert_eq!(entries[0].finding_id, None);
}

#[test]
fn parse_rejects_path_selector_with_unknown_static_class() {
    let text = r#"
schema_version = 1

[[suppressions]]
kind = "exposure_gap"
path = "docs/gen/**"
static_class = "not_a_class"
reason = "typo'd class must fail loudly"
owner = "repo-owner"
"#;
    let (entries, violations) = parse_suppressions_manifest(text);
    assert!(entries.is_empty());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("`static_class` `not_a_class` is not a known exposure class")),
        "violations: {violations:?}"
    );
}

/// #4480: an explicit `--suppression-policy` naming an endless device must
/// fail closed. The device is refused as a non-regular file before it is
/// opened, so it is never read.
#[cfg(unix)]
#[test]
fn load_check_suppression_policy_refuses_endless_device() -> Result<(), String> {
    let err = load_check_suppression_policy(std::path::Path::new("/dev/zero"))
        .err()
        .ok_or("an endless suppression policy input must be an error")?;
    assert!(
        err.contains("failed to read suppression policy `/dev/zero`")
            && err.contains("not a regular file"),
        "{err}"
    );
    Ok(())
}

#[test]
fn load_check_suppression_policy_fails_closed_on_missing_and_invalid_files() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-check-suppression-policy-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir: {e}"))?;

    // Missing file → Err naming the path.
    let missing = dir.join("missing.toml");
    let err = load_check_suppression_policy(&missing)
        .err()
        .ok_or("missing policy file must be an error")?;
    assert!(err.contains("failed to read suppression policy"));

    // Malformed file → Err naming the actual file, not the default
    // `.ripr/suppressions.toml` location.
    let invalid = dir.join("invalid.toml");
    std::fs::write(
        &invalid,
        "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\n",
    )
    .map_err(|e| format!("write: {e}"))?;
    let err = load_check_suppression_policy(&invalid)
        .err()
        .ok_or("invalid policy file must be an error")?;
    assert!(err.contains("is invalid"));
    assert!(err.contains("invalid.toml"), "err: {err}");
    assert!(!err.contains(SUPPRESSIONS_PATH), "err: {err}");

    // Valid file → entries.
    let valid = dir.join("valid.toml");
    std::fs::write(
        &valid,
        "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\npath = \"docs/**\"\nreason = \"generated\"\nowner = \"repo-owner\"\n",
    )
    .map_err(|e| format!("write: {e}"))?;
    let entries = load_check_suppression_policy(&valid)?;
    assert_eq!(entries.len(), 1);

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

/// #16357: a Windows `--root .` join reaches the loader as
/// `.\.ripr/suppressions.toml`; the refusal names it through the house
/// human-path rule, never with mixed separators.
#[test]
fn check_suppression_policy_missing_file_names_one_separator_style() -> Result<(), String> {
    let joined = Path::new(".\\ripr-16357-missing\\.ripr/suppressions.toml");
    let err = load_check_suppression_policy_on(joined, true)
        .err()
        .ok_or("missing policy file must be an error")?;
    assert!(
        err.starts_with(
            "failed to read suppression policy `./ripr-16357-missing/.ripr/suppressions.toml`:"
        ),
        "err: {err}"
    );
    assert!(!err.contains('\\'), "err: {err}");
    Ok(())
}

/// #16357: header and every per-problem line name the policy the same
/// normalized way on Windows. A Unix filename may contain a literal `\`,
/// so the file exists on this host while the Windows rule is applied;
/// on Unix the same path keeps its backslash, which names that file.
#[cfg(unix)]
#[test]
fn check_suppression_policy_problems_name_one_separator_style() -> Result<(), String> {
    let dir = std::env::temp_dir().join(format!(
        "ripr-check-suppression-policy-16357-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).map_err(|e| format!("mkdir: {e}"))?;
    let policy = dir.join(".ripr\\suppressions.toml");
    std::fs::write(
        &policy,
        "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nreason = 42\n",
    )
    .map_err(|e| format!("write: {e}"))?;
    let normalized = format!("{}/.ripr/suppressions.toml", dir.display());

    let err = load_check_suppression_policy_on(&policy, true)
        .err()
        .ok_or("invalid policy file must be an error")?;
    let mut lines = err.lines();
    assert_eq!(
        lines.next(),
        Some(
            format!(
                "suppression policy `{normalized}` is invalid; fix each problem listed below, then rerun:"
            )
            .as_str()
        ),
        "err: {err}"
    );
    let problems: Vec<&str> = lines.collect();
    assert!(!problems.is_empty(), "err: {err}");
    for problem in &problems {
        assert!(
            problem.starts_with(&format!("{normalized}:")),
            "problem: {problem}"
        );
    }
    assert!(!err.contains('\\'), "err: {err}");
    // Every parser prefix was renamed: no line still opens with the
    // default location (the renamed name ends with it, so only the
    // line start discriminates).
    assert!(
        !problems.iter().any(|p| p.starts_with(SUPPRESSIONS_PATH)),
        "err: {err}"
    );

    // The Unix rule keeps the literal backslash: it names this file.
    let unix_err = load_check_suppression_policy_on(&policy, false)
        .err()
        .ok_or("invalid policy file must be an error")?;
    assert!(
        unix_err.contains(&format!("`{}`", policy.display())),
        "err: {unix_err}"
    );

    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

// ── owner-scoped `function` selector (#13895) ──

fn function_entry_manifest(extra: &str) -> String {
    format!(
        "schema_version = 1\n\n[[suppressions]]\nkind = \"exposure_gap\"\n{extra}reason = \"accepted retry debt\"\nowner = \"team-retry\"\n"
    )
}

#[test]
fn parse_accepts_path_plus_function_selector() {
    let text = function_entry_manifest("path = \"src/retry.rs\"\nfunction = \"retry_allowed\"\n");
    let (entries, violations) = parse_suppressions_manifest(&text);
    assert!(violations.is_empty(), "{violations:?}");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].path.as_deref(), Some("src/retry.rs"));
    assert_eq!(entries[0].function.as_deref(), Some("retry_allowed"));
    assert!(entries[0].finding_id.is_none());
}

#[test]
fn parse_rejects_function_without_path() {
    let text = function_entry_manifest("function = \"retry_allowed\"\n");
    let (entries, violations) = parse_suppressions_manifest(&text);
    assert!(entries.is_empty());
    assert!(
        violations.iter().any(|v| v.contains("requires `path`")
            || v.contains("requires `finding_id`, a `path` glob, or `path` + `function`")),
        "{violations:?}"
    );
}

#[test]
fn parse_rejects_entry_with_no_selector() {
    let text = function_entry_manifest("");
    let (entries, violations) = parse_suppressions_manifest(&text);
    assert!(entries.is_empty());
    assert!(
        violations
            .iter()
            .any(|v| v.contains("requires `finding_id`, a `path` glob, or `path` + `function`")),
        "{violations:?}"
    );
}

#[test]
fn parse_rejects_function_with_finding_id_glob_path_or_ambiguous_owner() {
    let with_id = function_entry_manifest(
        "finding_id = \"predicate:a6b70212\"\npath = \"src/retry.rs\"\nfunction = \"retry_allowed\"\n",
    );
    let (_, violations) = parse_suppressions_manifest(&with_id);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("cannot be combined with `finding_id`")),
        "{violations:?}"
    );
    let glob = function_entry_manifest("path = \"src/**\"\nfunction = \"retry_allowed\"\n");
    let (_, violations) = parse_suppressions_manifest(&glob);
    assert!(
        violations.iter().any(|v| v.contains("must not be a glob")),
        "{violations:?}"
    );
    let ambiguous =
        function_entry_manifest("path = \"src/retry.rs\"\nfunction = \"retry_allowed#L12\"\n");
    let (_, violations) = parse_suppressions_manifest(&ambiguous);
    assert!(
        violations.iter().any(|v| v.contains("line-disambiguated")),
        "{violations:?}"
    );
    for dotted in ["./src/retry.rs", "src/../src/retry.rs"] {
        let manifest = function_entry_manifest(&format!(
            "path = \"{dotted}\"\nfunction = \"retry_allowed\"\n"
        ));
        let (_, violations) = parse_suppressions_manifest(&manifest);
        assert!(
            violations
                .iter()
                .any(|v| v.contains("plain root-relative path")),
            "{dotted}: {violations:?}"
        );
    }
    let blank = function_entry_manifest("path = \"src/retry.rs\"\nfunction = \" \"\n");
    let (_, violations) = parse_suppressions_manifest(&blank);
    assert!(
        violations.iter().any(|v| v.contains("`function` is blank")),
        "{violations:?}"
    );
}

#[test]
fn parse_rejects_function_on_test_efficiency_and_duplicate_function_selectors() {
    let te = "schema_version = 1\n\n[[suppressions]]\nkind = \"test_efficiency\"\ntest = \"t\"\nfunction = \"f\"\nreason = \"r\"\nowner = \"o\"\n";
    let (_, violations) = parse_suppressions_manifest(te);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("does not accept `function`")),
        "{violations:?}"
    );
    let entry = "[[suppressions]]\nkind = \"exposure_gap\"\npath = \"src/retry.rs\"\nfunction = \"retry_allowed\"\nreason = \"r\"\nowner = \"o\"\n";
    let dup = format!("schema_version = 1\n\n{entry}\n{entry}");
    let (_, violations) = parse_suppressions_manifest(&dup);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("duplicate selector function")),
        "{violations:?}"
    );
}

#[test]
fn parse_still_rejects_unknown_fields_next_to_function() {
    let text = function_entry_manifest(
        "path = \"src/retry.rs\"\nfunction = \"retry_allowed\"\nfunc = \"typo\"\n",
    );
    let (_, violations) = parse_suppressions_manifest(&text);
    assert!(
        violations
            .iter()
            .any(|v| v.contains("unsupported `[[suppressions]]` field `func`")),
        "{violations:?}"
    );
}

fn function_entry(path: &str, function: &str, expires: Option<&str>) -> SuppressionEntry {
    SuppressionEntry {
        kind: SuppressionKind::ExposureGap,
        finding_id: None,
        test: None,
        path: Some(path.to_string()),
        function: Some(function.to_string()),
        reason: "accepted retry debt".to_string(),
        owner: "team-retry".to_string(),
        expires: expires.map(str::to_string),
        scope: None,
        created_at: None,
        last_seen: None,
        review_by: None,
        expected_visibility: None,
        static_class: None,
        language: None,
        language_status: None,
        block_line: 3,
    }
}

#[test]
fn function_selector_survives_expression_edit_and_spares_other_functions() {
    let entries = vec![function_entry("src/retry.rs", "retry_allowed", None)];
    // `attempts <= 3` -> `predicate:a6b70212`, `attempts <= 4` ->
    // `predicate:4547a614`: the finding id changes, the owner does not.
    let before = vec![
        candidate_in("predicate:a6b70212", "src/retry.rs", Some("retry_allowed")),
        candidate_in("predicate:other0001", "src/retry.rs", Some("backoff_ms")),
    ];
    let after = vec![
        candidate_in("predicate:4547a614", "src/retry.rs", Some("retry_allowed")),
        candidate_in("predicate:other0001", "src/retry.rs", Some("backoff_ms")),
    ];
    for candidates in [&before, &after] {
        let (matched, warnings) = apply_check_suppressions(candidates, &entries, "2026-01-01");
        assert_eq!(matched.len(), 1, "{matched:?}");
        assert!(warnings.is_empty(), "{warnings:?}");
        assert_eq!(
            matched.values().next().map(String::as_str),
            Some("src/retry.rs::retry_allowed")
        );
        // Negative control: the function G in the same file is not suppressed.
        assert!(!matched.contains_key("predicate:other0001"));
    }
    assert!(before[0].finding_id != after[0].finding_id);
    assert!(
        apply_check_suppressions(&before, &entries, "2026-01-01")
            .0
            .contains_key("predicate:a6b70212")
    );
    assert!(
        apply_check_suppressions(&after, &entries, "2026-01-01")
            .0
            .contains_key("predicate:4547a614")
    );
}

#[test]
fn function_selector_fails_closed_on_path_name_missing_or_expired() {
    let entries = vec![function_entry("src/retry.rs", "retry_allowed", None)];
    let cases = [
        // Same function name in another file.
        candidate_in("a", "src/other.rs", Some("retry_allowed")),
        // Impl-qualified owner is a different identity than the bare name.
        candidate_in("b", "src/retry.rs", Some("impl Retry::retry_allowed")),
        // Prefix of the name is not the name.
        candidate_in("c", "src/retry.rs", Some("retry_allowed_v2")),
        // Missing or ambiguous owner identity.
        candidate_in("d", "src/retry.rs", None),
    ];
    let (matched, warnings) = apply_check_suppressions(&cases, &entries, "2026-01-01");
    assert!(matched.is_empty(), "{matched:?}");
    assert!(
        warnings
            .iter()
            .any(|w| w.contains("did not match any current finding")),
        "{warnings:?}"
    );

    let qualified = vec![function_entry(
        "src/retry.rs",
        "impl Retry::retry_allowed",
        None,
    )];
    let (matched, _) = apply_check_suppressions(&cases, &qualified, "2026-01-01");
    assert_eq!(
        matched.keys().map(String::as_str).collect::<Vec<_>>(),
        ["b"]
    );

    let expired = vec![function_entry(
        "src/retry.rs",
        "retry_allowed",
        Some("2020-01-01"),
    )];
    let live = vec![candidate_in("e", "src/retry.rs", Some("retry_allowed"))];
    let (matched, warnings) = apply_check_suppressions(&live, &expired, "2026-01-01");
    assert!(matched.is_empty(), "expired entries must not apply");
    assert!(
        warnings.iter().any(|w| w.contains("expired")),
        "{warnings:?}"
    );
}

/// #21855: the preview adapters put their language before the file.
#[test]
fn owner_function_of_reads_preview_language_owners() {
    for (file, owner, wanted) in [
        (
            "pricing.py",
            "python:pricing.py::shipping",
            Some("shipping"),
        ),
        (
            "pricing.py",
            "python:pricing.py::Cart.total",
            Some("Cart.total"),
        ),
        (
            "src/pricing.ts",
            "typescript:src/pricing.ts::shipping",
            Some("shipping"),
        ),
        (
            "src/a.js",
            "javascript:src/a.js::shipping",
            Some("shipping"),
        ),
        ("lib/Shop.pm", "perl:lib/Shop.pm::total", Some("total")),
        ("pricing.py", "python:other/pricing.py::shipping", None),
        ("pricing.py", "python:pricing.py::", None),
        ("pricing.py", "elixir:pricing.py::shipping", None),
        ("pricing.py", "python:pricing.pyi::shipping", None),
    ] {
        assert_eq!(
            owner_function_of(file, Path::new(file), Some(owner)).as_deref(),
            wanted,
            "{owner}"
        );
    }
}

#[test]
fn owner_function_of_strips_the_file_and_rejects_ambiguous_owners() {
    let file = Path::new("src/retry.rs");
    assert_eq!(
        owner_function_of("src/retry.rs", file, Some("src/retry.rs::retry_allowed")).as_deref(),
        Some("retry_allowed")
    );
    assert_eq!(
        owner_function_of(
            "src/retry.rs",
            file,
            Some("src/retry.rs::impl Retry::allowed")
        )
        .as_deref(),
        Some("impl Retry::allowed")
    );
    assert_eq!(
        owner_function_of("src/retry.rs", file, Some("src\\retry.rs::inner::helper")).as_deref(),
        Some("inner::helper")
    );
    assert_eq!(owner_function_of("src/retry.rs", file, None), None);
    assert_eq!(
        owner_function_of("src/retry.rs", file, Some("src/other.rs::retry_allowed")),
        None
    );
    assert_eq!(
        owner_function_of("src/retry.rs", file, Some("src/retry.rs::")),
        None
    );
    // A percent-bearing file: the owner carries the stable escape while
    // the location is root-joined, so only the stable relative spelling
    // can match.
    assert_eq!(
        owner_function_of(
            "src/rate%limit.rs",
            Path::new("/repo/src/rate%limit.rs"),
            Some("src/rate%25limit.rs::allowed")
        )
        .as_deref(),
        Some("allowed")
    );
    assert_eq!(
        owner_function_of(
            "src/retry.rs",
            file,
            Some("src/retry.rs::retry_allowed#L12")
        ),
        None
    );
}
