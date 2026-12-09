#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::*;
const VALID: &str = "schema_version = 1\n[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"probe:one\"\nowner = \"alice\"\nreason = \"accepted debt\"\nexpires = \"2026-10-01\"\n";
#[test]
fn rejects_duplicate_owner() {
    let (entries, violations) = parse_suppressions_manifest(&format!("{VALID}owner = \"bob\"\n"));
    assert!(
        violations
            .iter()
            .any(|v| v.contains("duplicate") && v.contains("owner")),
        "entries={entries:?}, violations={violations:?}"
    );
}
#[test]
fn rejects_duplicate_expiry() {
    let (entries, violations) =
        parse_suppressions_manifest(&format!("{VALID}expires = \"2099-12-31\"\n"));
    assert!(
        violations
            .iter()
            .any(|v| v.contains("duplicate") && v.contains("expires")),
        "entries={entries:?}, violations={violations:?}"
    );
}
#[test]
fn rejects_duplicate_header() {
    let (_, violations) = parse_suppressions_manifest(&format!("schema_version = 1\n{VALID}"));
    assert!(
        violations
            .iter()
            .any(|v| v.contains("duplicate") && v.contains("schema_version")),
        "violations={violations:?}"
    );
}
#[test]
fn valid_policy_preserves_fields() {
    let (entries, violations) = parse_suppressions_manifest(VALID);
    assert!(violations.is_empty(), "{violations:?}");
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].owner, "alice");
    assert_eq!(entries[0].expires.as_deref(), Some("2026-10-01"));
}
#[test]
fn repeated_fields_in_distinct_entries_are_valid() {
    let policy = format!(
        "{VALID}[[suppressions]]\nkind = \"exposure_gap\"\nfinding_id = \"probe:two\"\nowner = \"bob\"\nreason = \"accepted debt\"\nexpires = \"2026-11-01\"\n"
    );
    let (entries, violations) = parse_suppressions_manifest(&policy);
    assert!(violations.is_empty(), "{violations:?}");
    assert_eq!(entries.len(), 2);
    assert_eq!(entries[1].owner, "bob");
}

#[test]
fn every_supported_field_rejects_identical_duplicate() {
    for (key, value) in [
        ("kind", "exposure_gap"),
        ("finding_id", "probe:one"),
        ("owner", "alice"),
        ("reason", "accepted debt"),
        ("expires", "2026-10-01"),
        ("path", "src/**"),
        ("scope", "reviewed"),
        ("created_at", "2026-01-01"),
        ("last_seen", "2026-01-01"),
        ("review_by", "2026-01-01"),
        ("expected_visibility", "suppressed_visible"),
        ("static_class", "weakly_exposed"),
        ("language", "rust"),
        ("language_status", "preview"),
        ("test", "sample_test"),
    ] {
        let valid = if key == "test" {
            VALID
                .replace("exposure_gap", "test_efficiency")
                .replace("finding_id = \"probe:one\"", "test = \"sample_test\"")
        } else {
            VALID.to_string()
        };
        let assignment = format!("{key} = \"{value}\"\n");
        let single = if valid.contains(&assignment) {
            valid
        } else {
            format!("{valid}{assignment}")
        };
        let (_, valid_violations) = parse_suppressions_manifest(&single);
        assert!(valid_violations.is_empty(), "{key}: {valid_violations:?}");
        let (_, violations) = parse_suppressions_manifest(&format!("{single}{assignment}"));
        assert_eq!(violations.len(), 1, "{key}: {violations:?}");
        assert!(
            violations[0].contains("duplicate") && violations[0].contains(&format!("`{key}`")),
            "{key}: {violations:?}"
        );
    }
}
#[test]
fn duplicate_error_names_both_lines_and_preserves_first_value() {
    let (entries, violations) = parse_suppressions_manifest(&format!("{VALID}owner = \"bob\"\n"));
    assert_eq!(
        violations,
        [
            ".ripr/suppressions.toml:8 duplicate `[[suppressions]]` field `owner` (first declared at line 5)"
        ]
    );
    assert_eq!(entries[0].owner, "alice");
}
#[test]
fn blank_value_cannot_be_repaired_by_duplicate() {
    let policy = VALID.replace("owner = \"alice\"", "owner = \"\"\nowner = \"alice\"");
    let (entries, violations) = parse_suppressions_manifest(&policy);
    assert!(entries.is_empty(), "{entries:?}");
    assert!(
        violations
            .iter()
            .any(|v| v.contains("duplicate") && v.contains("owner")),
        "{violations:?}"
    );
    assert!(
        violations.iter().any(|v| v.contains("`owner` is blank")),
        "{violations:?}"
    );
}

#[test]
fn public_loaders_fail_closed_and_name_the_supplied_policy() -> Result<(), String> {
    let root =
        std::env::temp_dir().join(format!("ripr-duplicate-suppression-{}", std::process::id()));
    std::fs::create_dir(&root).map_err(|e| e.to_string())?;
    let path = root.join("custom-policy.toml");
    std::fs::write(&path, format!("{VALID}expires = \"2099-12-31\"\n"))
        .map_err(|e| e.to_string())?;
    let error = load_check_suppression_policy(&path)
        .err()
        .ok_or("duplicate policy must fail closed")?;
    assert!(error.contains("custom-policy.toml:8 duplicate"), "{error}");
    assert!(!error.contains(SUPPRESSIONS_PATH), "{error}");
    crate::output::suppressions::load_suppressions_for_root_at(
        &root,
        Path::new("custom-policy.toml"),
    )
    .err()
    .ok_or("duplicate implicit policy must fail closed")?;
    std::fs::write(&path, VALID).map_err(|e| e.to_string())?;
    assert_eq!(load_check_suppression_policy(&path)?.len(), 1);
    assert_eq!(
        crate::output::suppressions::load_suppressions_for_root_at(
            &root,
            Path::new("custom-policy.toml")
        )
        .map_err(|e| e.join("\n"))?
        .len(),
        1
    );
    assert!(
        crate::output::suppressions::load_suppressions_for_root_at(
            &root,
            Path::new("missing.toml")
        )
        .map_err(|e| e.join("\n"))?
        .is_empty()
    );
    load_check_suppression_policy(&root.join("missing.toml"))
        .err()
        .ok_or("missing explicit policy must fail closed")?;
    std::fs::remove_dir_all(&root).map_err(|e| e.to_string())?;
    Ok(())
}

/// A checkout can make its suppressions manifest a link to a file outside
/// the repository; the parser would echo that file's keys (#15546). The
/// loader must refuse it by configured path only, while an in-root link
/// keeps working.
#[cfg(unix)]
#[test]
fn root_loader_refuses_a_manifest_link_that_leaves_the_root() -> Result<(), String> {
    let base = std::env::temp_dir().join(format!(
        "ripr-suppression-link-escape-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let root = base.join("repo");
    std::fs::create_dir_all(root.join(".ripr")).map_err(|e| e.to_string())?;
    let outside = base.join("outside-secret.toml");
    std::fs::write(&outside, "outside_secret_key = \"value\"\n").map_err(|e| e.to_string())?;
    let manifest = Path::new(".ripr/suppressions.toml");
    std::os::unix::fs::symlink(&outside, root.join(manifest)).map_err(|e| e.to_string())?;

    let refused = load_suppressions_for_root_at(&root, manifest)
        .err()
        .ok_or("a manifest link out of the root must be refused")?;
    let text = refused.join("\n");
    assert!(
        text.contains("resolves outside the repository root"),
        "{text}"
    );
    assert!(text.contains(".ripr/suppressions.toml"), "{text}");
    assert!(!text.contains("outside_secret_key"), "{text}");
    assert!(!text.contains("outside-secret"), "{text}");

    // Control: the same link target inside the root is read and parsed,
    // so the refusal above is containment, not a broken link.
    let inside = root.join("policy.toml");
    std::fs::write(&inside, VALID).map_err(|e| e.to_string())?;
    std::fs::remove_file(root.join(manifest)).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&inside, root.join(manifest)).map_err(|e| e.to_string())?;
    assert_eq!(
        load_suppressions_for_root_at(&root, manifest)
            .map_err(|e| e.join("\n"))?
            .len(),
        1
    );
    // An in-root FIFO is refused instead of blocking the read.
    std::fs::remove_file(root.join(manifest)).map_err(|e| e.to_string())?;
    let made = std::process::Command::new("mkfifo")
        .arg(root.join(manifest))
        .status()
        .map_err(|e| format!("mkfifo: {e}"))?;
    assert!(made.success(), "mkfifo failed");
    let (tx, rx) = std::sync::mpsc::channel();
    let probe = root.clone();
    std::thread::spawn(move || {
        let _ = tx.send(load_suppressions_for_root_at(&probe, manifest));
    });
    let refused = rx
        .recv_timeout(std::time::Duration::from_secs(10))
        .map_err(|e| format!("a FIFO manifest blocked the loader: {e}"))?;
    let refused = refused
        .err()
        .ok_or("a FIFO manifest must be refused")?
        .join("\n");
    assert!(refused.contains("not a regular file"), "{refused}");

    // A link loop is an unreadable manifest, not an absent one.
    std::fs::remove_file(root.join(manifest)).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink("suppressions.toml", root.join(manifest))
        .map_err(|e| e.to_string())?;
    let refused = read_root_manifest(&root, manifest)
        .err()
        .ok_or("a manifest link loop must be refused, not read as absent")?;
    assert!(refused.contains("cannot be resolved"), "{refused}");
    assert!(refused.contains(".ripr/suppressions.toml"), "{refused}");

    // A parent-directory link (`.ripr -> outside`) escapes the same way.
    std::fs::remove_dir_all(root.join(".ripr")).map_err(|e| e.to_string())?;
    let outside_dir = base.join("outside-dir");
    std::fs::create_dir_all(&outside_dir).map_err(|e| e.to_string())?;
    std::fs::write(
        outside_dir.join("suppressions.toml"),
        "outside_dir_key = \"value\"\n",
    )
    .map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink(&outside_dir, root.join(".ripr")).map_err(|e| e.to_string())?;
    let refused = load_suppressions_for_root_at(&root, manifest)
        .err()
        .ok_or("a parent-directory link out of the root must be refused")?
        .join("\n");
    assert!(
        refused.contains("resolves outside the repository root"),
        "{refused}"
    );
    assert!(!refused.contains("outside_dir_key"), "{refused}");
    // The shared reader that `policy suppression-health` uses refuses too.
    let shared = read_root_manifest(&root, manifest)
        .err()
        .ok_or("the shared manifest reader must refuse the escape")?;
    assert!(
        shared.contains("resolves outside the repository root"),
        "{shared}"
    );
    assert!(!shared.contains("outside-dir"), "{shared}");
    std::fs::remove_dir_all(&base).map_err(|e| e.to_string())?;
    Ok(())
}

#[test]
fn duplicate_empty_optional_values_are_not_silently_replaced() {
    for key in [
        "scope",
        "expected_visibility",
        "static_class",
        "language",
        "language_status",
    ] {
        let single = format!("{VALID}{key} = \"\"\n");
        let (entries, violations) = parse_suppressions_manifest(&single);
        assert!(violations.is_empty(), "{key}: {violations:?}");
        assert_eq!(entries.len(), 1);
        let (entries, violations) =
            parse_suppressions_manifest(&format!("{single}{key} = \"reviewed\"\n"));
        assert_eq!(
            violations,
            [format!(
                ".ripr/suppressions.toml:9 duplicate `[[suppressions]]` field `{key}` (first declared at line 8)"
            )]
        );
        let retained = match key {
            "scope" => entries[0].scope.as_deref(),
            "expected_visibility" => entries[0].expected_visibility.as_deref(),
            "static_class" => entries[0].static_class.as_deref(),
            "language" => entries[0].language.as_deref(),
            "language_status" => entries[0].language_status.as_deref(),
            _ => None,
        };
        assert_eq!(retained, Some(""), "{key}");
    }
}
#[test]
fn supported_quoted_values_keep_delimiters_and_empty_metadata() {
    let policy = VALID.replace("accepted debt", "reviewed # scope = pricing") + "scope = \"\"\n";
    let (entries, violations) = parse_suppressions_manifest(&policy);
    assert!(violations.is_empty(), "{violations:?}");
    assert_eq!(entries[0].reason, "reviewed # scope = pricing");
    assert_eq!(entries[0].scope.as_deref(), Some(""));
}
#[test]
fn unsupported_literal_values_and_quoted_keys_still_fail() {
    for policy in [
        VALID.replace("owner = \"alice\"", "owner = 'alice'"),
        VALID.replace("owner = \"alice\"", "\"owner\" = \"alice\""),
        VALID.replace("owner = \"alice\"", "'owner' = \"alice\""),
    ] {
        let (entries, violations) = parse_suppressions_manifest(&policy);
        assert!(entries.is_empty(), "{entries:?}");
        assert!(!violations.is_empty());
    }
}
#[test]
fn repeated_malformed_assignment_preserves_the_original_location() {
    let policy = VALID.replace(
        "owner = \"alice\"",
        "owner = 'alice'\nowner = \"alice\"\nowner = \"bob\"",
    );
    let (_, violations) = parse_suppressions_manifest(&policy);
    assert!(
        violations
            .iter()
            .any(|v| v.contains(".ripr/suppressions.toml:5 expected quoted string")),
        "{violations:?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains(":6 duplicate") && v.contains("first declared at line 5")),
        "{violations:?}"
    );
    assert!(
        violations
            .iter()
            .any(|v| v.contains(":7 duplicate") && v.contains("first declared at line 5")),
        "{violations:?}"
    );
}
