#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

fn render_value(json: &str) -> Result<Value, String> {
    render_value_with_root(Path::new("."), json)
}

fn render_value_with_root(root: &Path, json: &str) -> Result<Value, String> {
    let rendered = render_swarm_ingest_json(json, "agent-result.json", root)?;
    serde_json::from_str(&rendered)
        .map_err(|err| format!("rendered ingest JSON should parse: {err}"))
}

#[test]
fn ingest_flags_forbidden_edits_before_success_claims() -> Result<(), String> {
    let value = render_value(
        r#"{
              "packet": {
                "gap_id": "gap:python:pricing",
                "canonical_gap_id": "python:app/pricing.py:calculate_discount:predicate_boundary:amount>=threshold",
                "allowed_files": ["tests/test_pricing.py"],
                "forbidden_files": ["app/pricing.py"]
              },
              "attempt": {
                "status": "completed",
                "edited_files": ["tests/test_pricing.py", "app/pricing.py"],
                "verify": {"status": "passed", "exit_code": 0}
              },
              "receipt": {"provenance": {"movement": "resolved"}}
            }"#,
    )?;

    assert_eq!(value["classification"]["state"], "edited_forbidden_file");
    assert_eq!(value["classification"]["outcome"], "unknown");
    assert_eq!(value["attempt_outcome"], "unknown");
    assert_eq!(value["safety"]["forbidden_edit_flagged"], true);
    assert_eq!(
        value["evidence"]["edited_forbidden_files"],
        serde_json::json!(["app/pricing.py"])
    );
    assert_eq!(value["safety"]["trusted_success"], false);
    Ok(())
}

// --- #5984: path-spelling discriminators for the forbidden-edit guard --

/// Path separators for runtime-assembled machine-shaped test paths;
/// committed sources must not carry host-specific absolute path literals
/// (check-local-context).
const SEP: char = '/';
const BSEP: char = '\\';

/// One forbidden-edit repro body from #5984: verify passed and the receipt
/// claims `resolved` with full provenance, so on the old raw-string
/// comparison every non-exact spelling classified `closed`/`resolved`.
fn forbidden_edit_repro_json(edited_files_json: &str) -> String {
    format!(
        r#"{{
              "packet": {{
                "gap_id": "gap:pr:gap:python:src/pricing.py:calculate_discount:predicate_boundary:amount>=threshold",
                "allowed_files": ["tests/test_pricing.py"],
                "forbidden_files": ["src/pricing.py"]
              }},
              "attempt": {{
                "status": "completed",
                "edited_files": {edited_files_json},
                "verify": {{"status": "passed", "exit_code": 0}}
              }},
              "receipt": {{
                "provenance": {{
                  "movement": "resolved",
                  "before_artifact": {{"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"}},
                  "after_artifact": {{"sha256": "ddee55667788aaddddee55667788aaddddee55667788aaddddee55667788aadd"}}
                }}
              }}
            }}"#
    )
}

fn assert_forbidden_edit_witness(value: &Value, expected_edited_forbidden: &[&str]) {
    assert_eq!(value["classification"]["state"], "edited_forbidden_file");
    assert_eq!(value["classification"]["outcome"], "unknown");
    assert_eq!(value["attempt_outcome"], "unknown");
    assert_eq!(
        value["classification"]["reason"].as_str(),
        Some(ingest_reason::FORBIDDEN_EDIT),
        "the pinned forbidden_edit token must witness the guard, not a prose reason"
    );
    assert_eq!(value["safety"]["forbidden_edit_flagged"], true);
    let flagged: Vec<&str> = value["evidence"]["edited_forbidden_files"]
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(Value::as_str)
                .collect::<Vec<&str>>()
        })
        .unwrap_or_default();
    assert_eq!(flagged, expected_edited_forbidden);
}

#[test]
fn ingest_flags_forbidden_edit_spelled_with_different_case() -> Result<(), String> {
    // #5984 repro 1: `SRC/PRICING.py` names the same file as the forbidden
    // `src/pricing.py` on this case-insensitive host; the guard must fail
    // closed instead of classifying the attempt closed/resolved.
    let value = render_value(&forbidden_edit_repro_json(
        r#"["tests/test_pricing.py", "SRC/PRICING.py"]"#,
    ))?;
    assert_forbidden_edit_witness(&value, &["SRC/PRICING.py"]);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );
    Ok(())
}

#[test]
fn ingest_flags_forbidden_edit_spelled_as_absolute_path_under_root() -> Result<(), String> {
    // #5984 repro 2: agent tool output reports absolute paths; one under
    // --root must normalize to the root-relative forbidden entry. The
    // verbatim `\\?\` root form (what `Path::canonicalize` returns on
    // Windows) must anchor the same files. The machine-shaped path
    // literals are assembled at runtime so committed sources carry no
    // host-specific absolute paths (check-local-context).
    let root_text = format!("F:{}Temp{}r3-queue{}scratch{}app", SEP, SEP, SEP, SEP);
    let root = Path::new(&root_text);
    let edited_forward = format!("{root_text}/src/pricing.py");
    let edited_json = serde_json::to_string(&edited_forward)
        .map_err(|error| format!("encode edited path: {error}"))?;
    let value = render_value_with_root(
        root,
        &forbidden_edit_repro_json(&format!(r#"["tests/test_pricing.py", {edited_json}]"#)),
    )?;
    assert_forbidden_edit_witness(&value, &[edited_forward.as_str()]);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );

    let edited_backslash = format!(
        "F:{}Temp{}r3-queue{}scratch{}app{}src{}pricing.py",
        BSEP, BSEP, BSEP, BSEP, BSEP, BSEP
    );
    let edited_backslash_json = serde_json::to_string(&edited_backslash)
        .map_err(|error| format!("encode edited path: {error}"))?;
    let backslash = render_value_with_root(
        root,
        &forbidden_edit_repro_json(&format!(
            r#"["tests/test_pricing.py", {edited_backslash_json}]"#
        )),
    )?;
    assert_forbidden_edit_witness(&backslash, &[edited_backslash.as_str()]);

    let verbatim_root_text = format!(
        r"\\?\F:{}Temp{}r3-queue{}scratch{}app",
        BSEP, BSEP, BSEP, BSEP
    );
    let verbatim_root = Path::new(&verbatim_root_text);
    let verbatim = render_value_with_root(
        verbatim_root,
        &forbidden_edit_repro_json(&format!(r#"["tests/test_pricing.py", {edited_json}]"#)),
    )?;
    assert_forbidden_edit_witness(&verbatim, &[edited_forward.as_str()]);
    Ok(())
}

#[test]
fn ingest_flags_forbidden_edit_spelled_with_dot_dot_segments() -> Result<(), String> {
    // #5984 repro 3: `..` segments resolve to the same file.
    let value = render_value(&forbidden_edit_repro_json(
        r#"["tests/test_pricing.py", "tests/../src/pricing.py"]"#,
    ))?;
    assert_forbidden_edit_witness(&value, &["tests/../src/pricing.py"]);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );
    Ok(())
}

#[test]
fn ingest_flags_forbidden_edit_climbing_out_of_and_back_into_the_root() -> Result<(), String> {
    // CodeRabbit review on #6289: `../app/src/pricing.py` under root
    // `/x/app` resolves back inside the root, so it must match the
    // root-relative forbidden entry instead of passing as outside-root.
    let value = render_value_with_root(
        Path::new("/x/app"),
        &forbidden_edit_repro_json(r#"["tests/test_pricing.py", "../app/src/pricing.py"]"#),
    )?;
    assert_forbidden_edit_witness(&value, &["../app/src/pricing.py"]);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );

    // A climb that stays above the root stays outside-root evidence.
    let outside = render_value_with_root(
        Path::new("/x/app"),
        &forbidden_edit_repro_json(r#"["tests/test_pricing.py", "../elsewhere/src/pricing.py"]"#),
    )?;
    assert_eq!(outside["classification"]["state"], "closed");
    assert_eq!(outside["safety"]["forbidden_edit_flagged"], false);
    assert_eq!(
        outside["evidence"]["edited_files_outside_root"],
        serde_json::json!(["../elsewhere/src/pricing.py"])
    );
    Ok(())
}

#[test]
fn ingest_surfaces_edited_paths_outside_the_root() -> Result<(), String> {
    // #5984: entries that resolve outside the root cannot match a
    // root-relative forbidden entry; the guard surfaces them as unmatched
    // evidence instead of silently passing them.
    let value = render_value(&forbidden_edit_repro_json(
        r#"["tests/test_pricing.py", "/opt/elsewhere/evil.py", "../outside.py", "tests/../../outside-too.py"]"#,
    ))?;
    assert_eq!(value["classification"]["state"], "closed");
    assert_eq!(value["safety"]["forbidden_edit_flagged"], false);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([
            "/opt/elsewhere/evil.py",
            "../outside.py",
            "tests/../../outside-too.py"
        ])
    );
    Ok(())
}

#[test]
fn ingest_flags_forbidden_edit_spelled_with_verbatim_prefix() -> Result<(), String> {
    // PR review on #5984: the agent may report the very `\\?\` verbatim
    // prefix a Windows canonicalized root carries; the edited path is
    // normalized symmetrically with the root, so it still matches.
    let value = render_value_with_root(
        Path::new(r"\\?\F:\Temp\r3-queue\scratch\app"),
        &forbidden_edit_repro_json(
            r#"["tests/test_pricing.py", "\\\\?\\F:\\Temp\\r3-queue\\scratch\\app\\src\\pricing.py"]"#,
        ),
    )?;
    assert_forbidden_edit_witness(
        &value,
        &[r"\\?\F:\Temp\r3-queue\scratch\app\src\pricing.py"],
    );
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );
    Ok(())
}

#[test]
fn ingest_flags_existing_absolute_edit_via_filesystem_resolution() -> Result<(), String> {
    // PR review on #5984: when an absolute spelling exists on this host,
    // filesystem resolution anchors it under the root even when the
    // spellings differ (canonicalized case, separators).
    let root = std::env::temp_dir().join(format!(
        "ripr-ingest-fs-resolve-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create root: {error}"))?;
    std::fs::write(root.join("src").join("pricing.py"), "def x(): pass")
        .map_err(|error| format!("write fixture: {error}"))?;
    let edited = root.join("src").join("pricing.py");
    let edited_json = serde_json::to_string(&edited.to_string_lossy())
        .map_err(|error| format!("encode edited path: {error}"))?;
    let value = render_value_with_root(
        &root,
        &forbidden_edit_repro_json(&format!(r#"["tests/test_pricing.py", {edited_json}]"#)),
    )?;
    assert_forbidden_edit_witness(&value, &[edited.to_string_lossy().as_ref()]);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    Ok(())
}

#[cfg(windows)]
#[test]
fn ingest_flags_existing_absolute_edit_spelled_with_a_trailing_dot() -> Result<(), String> {
    // Win32 drops a trailing dot from a path component, so `src.\pricing.py`
    // names `src\pricing.py`. The lexical spelling keeps `src.`, which is no
    // root-relative forbidden entry, so only filesystem resolution anchors the
    // edit under the root (#5984). `canonicalize` answers on Windows with the
    // verbatim, backslash-separated form; read without folding the separators
    // that form named no absolute path, the ingest fell back to the lexical
    // spelling and passed a forbidden edit as closed (#19665).
    let root = std::env::temp_dir().join(format!(
        "ripr-ingest-trailing-dot-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create root: {error}"))?;
    std::fs::write(root.join("src").join("pricing.py"), "def x(): pass")
        .map_err(|error| format!("write fixture: {error}"))?;
    let edited = root.join("src.").join("pricing.py");
    let edited_json = serde_json::to_string(&edited.to_string_lossy())
        .map_err(|error| format!("encode edited path: {error}"))?;
    let value = render_value_with_root(
        &root,
        &forbidden_edit_repro_json(&format!(r#"["tests/test_pricing.py", {edited_json}]"#)),
    )?;
    assert_forbidden_edit_witness(&value, &[edited.to_string_lossy().as_ref()]);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn ingest_flags_forbidden_edit_reported_through_a_symlinked_root() -> Result<(), String> {
    // PR review on #5984: the edited path may reach the checkout through
    // a symlink alias of --root; filesystem resolution must anchor both
    // to the same real location.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let real = std::env::temp_dir().join(format!("ripr-ingest-symlink-real-{nanos}"));
    let link = std::env::temp_dir().join(format!("ripr-ingest-symlink-link-{nanos}"));
    std::fs::create_dir_all(real.join("src"))
        .map_err(|error| format!("create real root: {error}"))?;
    std::fs::write(real.join("src").join("pricing.py"), "def x(): pass")
        .map_err(|error| format!("write fixture: {error}"))?;
    std::os::unix::fs::symlink(&real, &link).map_err(|error| format!("create symlink: {error}"))?;
    let edited = format!("{}/src/pricing.py", link.display());
    let edited_json =
        serde_json::to_string(&edited).map_err(|error| format!("encode edited path: {error}"))?;
    let value = render_value_with_root(
        &link,
        &forbidden_edit_repro_json(&format!(r#"["tests/test_pricing.py", {edited_json}]"#)),
    )?;
    assert_forbidden_edit_witness(&value, &[edited.as_str()]);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );
    std::fs::remove_dir_all(&link).map_err(|error| format!("remove link: {error}"))?;
    std::fs::remove_dir_all(&real).map_err(|error| format!("remove real: {error}"))?;
    Ok(())
}

#[cfg(unix)]
#[test]
fn ingest_flags_forbidden_edit_reached_through_a_relative_symlink() -> Result<(), String> {
    // CodeRabbit review on #6289: editing a test-side symlink writes
    // through to the production file it targets; a root-relative entry
    // that names an existing symlink must resolve against the selected
    // root (never the process working directory) and match the
    // forbidden entry.
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!("ripr-ingest-rel-symlink-{nanos}"));
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create root: {error}"))?;
    std::fs::create_dir_all(root.join("tests"))
        .map_err(|error| format!("create tests: {error}"))?;
    std::fs::write(root.join("src").join("pricing.py"), "def x(): pass")
        .map_err(|error| format!("write fixture: {error}"))?;
    std::os::unix::fs::symlink("../src/pricing.py", root.join("tests").join("link.py"))
        .map_err(|error| format!("create symlink: {error}"))?;
    let value = render_value_with_root(&root, &forbidden_edit_repro_json(r#"["tests/link.py"]"#))?;
    assert_forbidden_edit_witness(&value, &["tests/link.py"]);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!([])
    );
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    Ok(())
}

#[test]
fn ingest_surfaces_unresolvable_drive_relative_edits_outside_the_root() -> Result<(), String> {
    // PR review on #5984: a drive-relative `X:name` spelling resolves
    // against that drive's current directory, not the selected root.
    // When it resolves to nothing here, containment cannot be
    // established, so it is surfaced for review instead of silently
    // counting as inside the root.
    let value = render_value(&forbidden_edit_repro_json(
        r#"["tests/test_pricing.py", "Z:definitely-absent-r3/src/pricing.py"]"#,
    ))?;
    assert_eq!(value["classification"]["state"], "closed");
    assert_eq!(value["safety"]["forbidden_edit_flagged"], false);
    assert_eq!(
        value["evidence"]["edited_files_outside_root"],
        serde_json::json!(["Z:definitely-absent-r3/src/pricing.py"])
    );
    Ok(())
}

#[test]
fn ingest_requires_verify_before_closure() -> Result<(), String> {
    let value = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:pricing"},
              "attempt": {"status": "completed", "edited_files": ["tests/test_pricing.py"]},
              "receipt": {"provenance": {"movement": "resolved"}}
            }"#,
    )?;

    assert_eq!(value["classification"]["state"], "uncertain");
    assert_eq!(value["classification"]["outcome"], "receipt_present");
    assert_eq!(value["evidence"]["verify"]["present"], false);
    assert_eq!(value["evidence"]["receipt"]["present"], true);
    // Verify-absent guard fires before the provenance check; reason is missing_verify.
    assert_eq!(
        value["classification"]["reason"].as_str(),
        Some(ingest_reason::MISSING_VERIFY)
    );
    Ok(())
}

#[test]
fn ingest_treats_a_receipt_verification_not_run_as_missing_verify() -> Result<(), String> {
    // #4234: an agent receipt carries `verification.status:
    // "verification_not_run"`. Ingested as-is, that must read as absent
    // verify evidence, never as a present verify result.
    let value = render_value(
        r#"{
              "verification": {"status": "verification_not_run", "commands_run": []},
              "provenance": {"movement": "improved"}
            }"#,
    )?;

    assert_eq!(value["evidence"]["verify"]["present"], false);
    assert_eq!(value["classification"]["state"], "uncertain");
    assert_eq!(
        value["next_action"]["summary"],
        "Run the packet verify command and attach the result before judging closure."
    );
    Ok(())
}

#[test]
fn ingest_classifies_stopped_failed_improved_and_closed_attempts() -> Result<(), String> {
    let stopped = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:stopped"},
              "attempt": {"status": "stopped", "stop_reason": "expected value is ambiguous"}
            }"#,
    )?;
    assert_eq!(stopped["classification"]["state"], "stopped_by_agent");
    assert_eq!(stopped["classification"]["outcome"], "attempted_no_receipt");

    let failed = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:failed"},
              "attempt": {"verify": {"status": "failed", "exit_code": 1}}
            }"#,
    )?;
    assert_eq!(failed["classification"]["state"], "verify_failed");
    assert_eq!(failed["classification"]["outcome"], "attempted_no_receipt");

    // Complete-evidence cases: verify passed + movement + before/after sha256 provenance.
    // These must still surface the correct positive outcome (no false suppression).
    let improved = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:improved"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {
                "provenance": {
                  "movement": "improved",
                  "before_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"},
                  "after_artifact": {"sha256": "ddee55667788aaddddee55667788aaddddee55667788aaddddee55667788aadd"}
                }
              }
            }"#,
    )?;
    assert_eq!(improved["classification"]["state"], "partially_improved");
    assert_eq!(improved["classification"]["outcome"], "evidence_improved");

    let closed = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:closed", "staleness_status": "not_evaluated"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {
                "provenance": {
                  "movement": "resolved",
                  "before_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"},
                  "after_artifact": {"sha256": "ddee55667788aaddddee55667788aaddddee55667788aaddddee55667788aadd"}
                }
              }
            }"#,
    )?;
    assert_eq!(closed["classification"]["state"], "closed");
    assert_eq!(closed["classification"]["outcome"], "resolved");

    let unchanged = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:unchanged"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {
                "provenance": {
                  "movement": "unchanged",
                  "before_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"},
                  "after_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"}
                }
              }
            }"#,
    )?;
    assert_eq!(unchanged["classification"]["state"], "uncertain");
    assert_eq!(unchanged["classification"]["outcome"], "evidence_unchanged");

    let regressed = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:regressed"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {
                "provenance": {
                  "movement": "regressed",
                  "before_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"},
                  "after_artifact": {"sha256": "ddee55667788aaddddee55667788aaddddee55667788aaddddee55667788aadd"}
                }
              }
            }"#,
    )?;
    assert_eq!(regressed["classification"]["state"], "uncertain");
    assert_eq!(regressed["classification"]["outcome"], "evidence_regressed");

    // Stale packet guard fires before the provenance check.
    let stale = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:stale", "staleness_status": "stale"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {"provenance": {"movement": "resolved"}}
            }"#,
    )?;
    assert_eq!(stale["classification"]["state"], "stale_packet");
    assert_eq!(stale["classification"]["outcome"], "unknown");
    assert_eq!(
        stale["classification"]["reason"].as_str(),
        Some(ingest_reason::STALE_PACKET)
    );
    Ok(())
}

// --- Fail-closed tests (RIPR-SPEC-0073 rule 5) -------------------------

#[test]
fn fail_closed_movement_claimed_without_before_sha256() -> Result<(), String> {
    // After sha256 present, before sha256 absent → fail closed.
    let value = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:no-before-sha"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {
                "provenance": {
                  "movement": "resolved",
                  "after_artifact": {"sha256": "ddee55667788aaddddee55667788aaddddee55667788aaddddee55667788aadd"}
                }
              }
            }"#,
    )?;
    assert_eq!(value["attempt_outcome"], "unknown");
    assert_eq!(value["classification"]["outcome"], "unknown");
    assert_eq!(
        value["classification"]["reason"].as_str(),
        Some(ingest_reason::MOVEMENT_WITHOUT_SNAPSHOT_PROVENANCE)
    );
    assert_eq!(
        value["evidence"]["receipt"]["provenance"]["snapshot_provenance_present"],
        false
    );
    Ok(())
}

#[test]
fn fail_closed_movement_claimed_without_after_sha256() -> Result<(), String> {
    // Before sha256 present, after sha256 absent → fail closed.
    let value = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:no-after-sha"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {
                "provenance": {
                  "movement": "improved",
                  "before_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"}
                }
              }
            }"#,
    )?;
    assert_eq!(value["attempt_outcome"], "unknown");
    assert_eq!(value["classification"]["outcome"], "unknown");
    assert_eq!(
        value["classification"]["reason"].as_str(),
        Some(ingest_reason::MOVEMENT_WITHOUT_SNAPSHOT_PROVENANCE)
    );
    Ok(())
}

#[test]
fn fail_closed_movement_claimed_without_any_sha256() -> Result<(), String> {
    // Both sha256 absent (existing fixture shape) → fail closed for any movement claim.
    for movement in &["resolved", "improved", "unchanged", "regressed"] {
        let json = format!(
            r#"{{
                  "packet": {{"gap_id": "gap:python:no-sha-{movement}"}},
                  "attempt": {{"verify": {{"status": "passed", "exit_code": 0}}}},
                  "receipt": {{"provenance": {{"movement": "{movement}"}}}}
                }}"#
        );
        let value = render_value(&json)?;
        assert_eq!(
            value["attempt_outcome"], "unknown",
            "movement={movement}: expected unknown outcome when sha256 absent"
        );
        assert_eq!(
            value["classification"]["reason"].as_str(),
            Some(ingest_reason::MOVEMENT_WITHOUT_SNAPSHOT_PROVENANCE),
            "movement={movement}: expected movement_without_snapshot_provenance reason"
        );
    }
    Ok(())
}

#[test]
fn fail_closed_verify_missing_but_movement_claimed() -> Result<(), String> {
    // Verify absent; movement claimed with full sha256 provenance → capped at
    // presence-based outcome (missing_verify fires before provenance check).
    let value = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:no-verify"},
              "receipt": {
                "provenance": {
                  "movement": "resolved",
                  "before_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"},
                  "after_artifact": {"sha256": "ddee55667788aaddddee55667788aaddddee55667788aaddddee55667788aadd"}
                }
              }
            }"#,
    )?;
    assert_ne!(value["attempt_outcome"], "resolved");
    assert_ne!(value["attempt_outcome"], "evidence_improved");
    assert_eq!(
        value["classification"]["reason"].as_str(),
        Some(ingest_reason::MISSING_VERIFY)
    );
    // Receipt is present, so presence-based outcome is receipt_present, not unknown.
    assert_eq!(value["attempt_outcome"], "receipt_present");
    Ok(())
}

#[test]
fn fail_closed_verify_failed_but_movement_claimed() -> Result<(), String> {
    // Verify failed; movement claimed with full sha256 provenance → capped at
    // presence-based outcome (verify_failed guard fires before provenance check).
    let value = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:verify-fail"},
              "attempt": {"verify": {"status": "failed", "exit_code": 1}},
              "receipt": {
                "provenance": {
                  "movement": "improved",
                  "before_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"},
                  "after_artifact": {"sha256": "ddee55667788aaddddee55667788aaddddee55667788aaddddee55667788aadd"}
                }
              }
            }"#,
    )?;
    assert_ne!(value["attempt_outcome"], "evidence_improved");
    assert_ne!(value["attempt_outcome"], "resolved");
    assert_eq!(value["classification"]["state"], "verify_failed");
    assert_eq!(
        value["classification"]["reason"].as_str(),
        Some(ingest_reason::MISSING_VERIFY)
    );
    assert_eq!(value["attempt_outcome"], "receipt_present");
    Ok(())
}

#[test]
fn fail_closed_forbidden_edit_with_resolved_claim_and_full_provenance() -> Result<(), String> {
    // Forbidden-edit guard fires first; resolved + full sha256 still → unknown.
    let value = render_value(
        r#"{
              "packet": {
                "gap_id": "gap:python:forbidden-resolved",
                "allowed_files": ["tests/test_pricing.py"],
                "forbidden_files": ["app/pricing.py"]
              },
              "attempt": {
                "status": "completed",
                "edited_files": ["tests/test_pricing.py", "app/pricing.py"],
                "verify": {"status": "passed", "exit_code": 0}
              },
              "receipt": {
                "provenance": {
                  "movement": "resolved",
                  "before_artifact": {"sha256": "aabbcc0011223344aabbcc0011223344aabbcc0011223344aabbcc0011223344"},
                  "after_artifact": {"sha256": "ddee55667788aaddddee55667788aaddddee55667788aaddddee55667788aadd"}
                }
              }
            }"#,
    )?;
    assert_eq!(value["attempt_outcome"], "unknown");
    assert_eq!(value["classification"]["state"], "edited_forbidden_file");
    assert_eq!(
        value["classification"]["reason"].as_str(),
        Some(ingest_reason::FORBIDDEN_EDIT)
    );
    assert_eq!(value["safety"]["forbidden_edit_flagged"], true);
    Ok(())
}

#[test]
fn complete_evidence_unchanged_and_regressed_still_surface() -> Result<(), String> {
    // Verify that unchanged/regressed with full provenance still surface
    // their correct outcomes (no false suppression).
    let unchanged = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:unchanged-complete"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {
                "provenance": {
                  "movement": "unchanged",
                  "before_artifact": {"sha256": "aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011"},
                  "after_artifact": {"sha256": "aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011"}
                }
              }
            }"#,
    )?;
    assert_eq!(unchanged["attempt_outcome"], "evidence_unchanged");
    assert_eq!(unchanged["classification"]["outcome"], "evidence_unchanged");
    assert_eq!(
        unchanged["evidence"]["receipt"]["provenance"]["snapshot_provenance_present"],
        true
    );

    let regressed = render_value(
        r#"{
              "packet": {"gap_id": "gap:python:regressed-complete"},
              "attempt": {"verify": {"status": "passed", "exit_code": 0}},
              "receipt": {
                "provenance": {
                  "movement": "regressed",
                  "before_artifact": {"sha256": "aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011aabb0011"},
                  "after_artifact": {"sha256": "ccdd2233ccdd2233ccdd2233ccdd2233ccdd2233ccdd2233ccdd2233ccdd2233"}
                }
              }
            }"#,
    )?;
    assert_eq!(regressed["attempt_outcome"], "evidence_regressed");
    assert_eq!(regressed["classification"]["outcome"], "evidence_regressed");
    Ok(())
}

// --- End fail-closed tests -----------------------------------------------

#[test]
fn python_preview_closed_agent_result_fixture_matches_expected_json() -> Result<(), String> {
    let input = include_str!(
        "../../../../../fixtures/first_successful_pr/python-preview-gap/inputs/agent-results/closed.json"
    );
    let expected = include_str!(
        "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/swarm-ingest/closed.json"
    );
    let rendered =
        render_swarm_ingest_json(input, "inputs/agent-results/closed.json", Path::new("."))?;
    let rendered: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("rendered ingest JSON should parse: {err}"))?;
    let expected: Value = serde_json::from_str(expected)
        .map_err(|err| format!("expected ingest JSON should parse: {err}"))?;

    assert_eq!(rendered, expected);
    assert_eq!(rendered["classification"]["state"], "closed");
    assert_eq!(rendered["attempt_outcome"], "resolved");
    assert_eq!(rendered["safety"]["forbidden_edit_flagged"], false);
    assert_eq!(
        rendered["evidence"]["receipt"]["provenance"]["snapshot_provenance_present"],
        true
    );
    Ok(())
}

#[test]
fn movement_without_provenance_fixture_matches_expected_json() -> Result<(), String> {
    let input = include_str!(
        "../../../../../fixtures/first_successful_pr/python-preview-gap/inputs/agent-results/movement_without_provenance.json"
    );
    let expected = include_str!(
        "../../../../../fixtures/first_successful_pr/python-preview-gap/expected/swarm-ingest/movement_without_provenance.json"
    );
    let rendered = render_swarm_ingest_json(
        input,
        "inputs/agent-results/movement_without_provenance.json",
        Path::new("."),
    )?;
    let rendered: Value = serde_json::from_str(&rendered)
        .map_err(|err| format!("rendered ingest JSON should parse: {err}"))?;
    let expected: Value = serde_json::from_str(expected)
        .map_err(|err| format!("expected ingest JSON should parse: {err}"))?;

    assert_eq!(rendered, expected);
    assert_eq!(rendered["attempt_outcome"], "unknown");
    assert_eq!(
        rendered["classification"]["reason"].as_str(),
        Some(ingest_reason::MOVEMENT_WITHOUT_SNAPSHOT_PROVENANCE)
    );
    assert_eq!(
        rendered["evidence"]["receipt"]["provenance"]["snapshot_provenance_present"],
        false
    );
    Ok(())
}
