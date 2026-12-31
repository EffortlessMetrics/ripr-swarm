#![cfg(not(ripr_lib_test_skip = "lsp"))]
use super::*;
use serde_json::json;
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// A checkout can commit `target/ripr/reports/*.json` itself, including as
/// a symlink to `/dev/zero` or (from an archive) a FIFO. Validation must
/// refuse both promptly instead of reading forever or blocking (#15275).
#[cfg(unix)]
#[test]
fn non_regular_workspace_gap_artifacts_are_refused_without_reading() -> Result<(), String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let root = crate::testing::fixture_temp_dir().join(format!(
        "ripr-gap-artifact-nonregular-{}-{nanos}",
        std::process::id()
    ));
    let reports = root.join("target/ripr/reports");
    fs::create_dir_all(&reports).map_err(|e| e.to_string())?;
    std::os::unix::fs::symlink("/dev/zero", root.join(DEFAULT_ACTIONABLE_GAPS_OUT))
        .map_err(|e| e.to_string())?;
    let fifo = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
    let made = std::process::Command::new("mkfifo")
        .arg(&fifo)
        .status()
        .map_err(|e| format!("mkfifo: {e}"))?;
    assert!(made.success(), "mkfifo failed");
    // Run on a thread so a regression fails instead of hanging the suite.
    let (tx, rx) = std::sync::mpsc::channel();
    let probe = root.clone();
    std::thread::spawn(move || {
        let report = validate_workspace_gap_artifact_report(
            &probe,
            &[LanguageId::Rust],
            &crate::config::RiprConfig::default(),
        );
        let _ = tx.send(report.rejections);
    });
    let rejections = rx
        .recv_timeout(std::time::Duration::from_secs(20))
        .map_err(|e| format!("non-regular gap artifacts were read or blocked: {e}"))?;
    let _ = fs::remove_dir_all(&root);
    assert_eq!(
        rejections,
        vec![
            GapArtifactRejection::MalformedArtifact("gap artifact file must be readable"),
            GapArtifactRejection::MalformedArtifact("gap artifact file must be readable"),
        ]
    );
    Ok(())
}

/// Windows consumer regression for the URI/identity owner, kept in this
/// module because the Windows advisory subset runs `lsp::gap_artifacts`
/// (#9504): `\` separates only here, and the owner folds case.
#[cfg(windows)]
#[test]
fn windows_uri_identity_uses_backslash_separator_and_case_fold() -> Result<(), String> {
    let native = ["C:", "Work", "Proj", "a.rs"].join("\\");
    let slash_lower = ["c:", "work", "proj", "a.rs"].join("/");
    let native_uri = super::super::uri::file_uri_for_path(Path::new(&native))?;
    let slash_uri = super::super::uri::file_uri_for_path(Path::new(&slash_lower))?;
    assert!(super::super::uri::file_uris_match(&native_uri, &slash_uri));
    assert_eq!(
        crate::output::path::path_identity_key(Path::new(&native)),
        crate::output::path::path_identity_key(Path::new(&slash_lower))
    );
    Ok(())
}

/// A Windows-produced report root spelled with `\` is not this Unix
/// workspace: it fails closed instead of aliasing `<root>/sub/proj`.
#[cfg(not(windows))]
#[test]
fn backslash_report_root_does_not_alias_slash_root_on_unix() {
    let root = Path::new("/w/sub/proj");
    assert!(matches!(
        validate_report_root(root, Some("/w/sub/proj")),
        Ok(())
    ));
    assert!(matches!(
        validate_report_root(root, Some("/w\\sub\\proj")),
        Err(GapArtifactRejection::WrongRoot(_))
    ));
}

/// #4001 review: only a top-level `--root .` is the route's root. Text
/// inside a quoted argument is data and stays as recorded, a root with a
/// space is quoted once, and binding twice changes nothing.
#[test]
fn bind_portable_command_binds_only_the_top_level_root() -> Result<(), String> {
    let root = crate::testing::fixture_temp_dir().join("ripr bind root");
    let bound = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    let cases = [
        (
            "ripr agent verify --root . --json".to_string(),
            format!("ripr agent verify --root {bound} --json"),
        ),
        // A recorded verify command inside a quoted argument is data.
        (
            "ripr receipt write --gap G --verify-command 'ripr check --root . --json' --status not_run".to_string(),
            "ripr receipt write --gap G --verify-command 'ripr check --root . --json' --status not_run".to_string(),
        ),
        (
            "ripr agent verify --note 'a --root . b' --root . --json".to_string(),
            format!("ripr agent verify --note 'a --root . b' --root {bound} --json"),
        ),
        // `./` is the same portable root as `.` (#17999).
        (
            "ripr agent verify --root ./ --json".to_string(),
            format!("ripr agent verify --root {bound} --json"),
        ),
        // No `--root`: workspace-relative by producer contract, unchanged.
        (
            "ripr outcome --before a.json --after b.json --format json".to_string(),
            "ripr outcome --before a.json --after b.json --format json".to_string(),
        ),
        // A whole quoted `'.'` is the same root once the shell unquotes it.
        (
            "ripr agent verify --root '.' --json".to_string(),
            format!("ripr agent verify --root {bound} --json"),
        ),
    ];
    for (command, expected) in cases {
        assert_binds(&root, &command, &expected)?;
    }

    // A workspace path's `&` is inert inside the bound root's quotes, so
    // the route is bound rather than left portable (Devin review).
    let amp_root = crate::testing::fixture_temp_dir().join("ripr a & b");
    let amp_bound = crate::agent::loop_commands::bound_root(&amp_root.to_string_lossy());
    let amp_arg = crate::agent::loop_commands::shell_arg(&amp_bound);
    assert_binds(
        &amp_root,
        "ripr agent verify --root . --json",
        &format!("ripr agent verify --root {amp_arg} --json"),
    )?;

    // A relative redirect target is anchored under the bound root.
    let target = "target/ripr/agent/agent-verify.json";
    let anchored = crate::agent::loop_commands::shell_arg(
        &crate::agent::loop_commands::anchored_redirect_target(&amp_bound, target),
    );
    assert_binds(
        &amp_root,
        &format!("ripr agent verify --root . --json > {target}"),
        &format!("ripr agent verify --root {amp_arg} --json > {anchored}"),
    )?;
    Ok(())
}

/// #4001 re-review: a bound command read back from diagnostics data is
/// offered again when it is exactly the binder's rendering, even with a
/// workspace path's `&`; anything appended to it is not.
#[test]
fn editor_command_is_safe_accepts_only_the_binders_rendering() -> Result<(), String> {
    let root = crate::testing::fixture_temp_dir().join("ripr a & b");
    let portable = "ripr agent verify --root . --json";
    let bound = bind_portable_command(&root, portable)
        .ok_or_else(|| "an `&` root must bind".to_string())?;
    assert!(editor_command_is_safe(&root, portable));
    assert!(editor_command_is_safe(&root, &bound));
    assert!(!editor_command_is_safe(
        &root,
        &format!("{bound}; touch pwned")
    ));
    assert!(!editor_command_is_safe(
        &root,
        &format!("{bound} & touch pwned")
    ));
    let other = crate::testing::fixture_temp_dir().join("ripr c & d");
    assert!(!editor_command_is_safe(&other, &bound));
    // The bound spelling placed inside quoted data puts its `&` at top
    // level, while the swapped text is a safe payload. Only the equality
    // with the binder's own rendering refuses it.
    let bound_arg = crate::agent::loop_commands::shell_arg(
        &crate::agent::loop_commands::bound_root(&root.to_string_lossy()),
    );
    let smuggled = format!("ripr agent verify --note 'x --root {bound_arg} y' --root . --json");
    assert!(!editor_command_is_safe(&root, &smuggled));
    Ok(())
}

/// #4001 review: a `--root .` route the binder cannot bind is withheld,
/// never shown portable.
#[test]
fn bind_portable_command_withholds_a_route_it_cannot_bind() {
    let control_root = crate::testing::fixture_temp_dir().join("ripr\u{202e}root");
    assert_eq!(
        bind_portable_command(&control_root, "ripr agent verify --root . --json"),
        None
    );
    // A `'\''` escape reopens a quote the token scan cannot follow, so a
    // route next to one is withheld rather than bound in the wrong place.
    let root = crate::testing::fixture_temp_dir().join("ripr-escape-root");
    assert_eq!(
        bind_portable_command(
            &root,
            "ripr receipt write --verify-command 'ripr check --note it'\\''s --root . --json' --root . --json",
        ),
        None
    );
    // A root the editor client refuses to copy (an apostrophe needs the
    // `'\''` escape) is withheld rather than shown uncopyable.
    let mut uncopyable = vec!["o'connor", "say \"hi\"", "tick`root", "smart\u{2019}quote"];
    // On Windows `\` is a separator and renders as `/`.
    if cfg!(unix) {
        uncopyable.push("back\\slash");
    }
    for name in uncopyable {
        let uncopyable_root = crate::testing::fixture_temp_dir().join(name);
        assert_eq!(
            bind_portable_command(&uncopyable_root, "ripr agent verify --root . --json"),
            None,
            "{name:?}"
        );
    }
    // A shell comment could hide the bound root, and two portable roots
    // are ambiguous; neither is bound.
    for command in [
        "ripr agent verify # --root . --json",
        "ripr agent verify --root . --json #note",
        "ripr agent verify --root . --root . --json",
        "ripr agent verify --root . --root ./sub --json",
        "ripr agent verify --root=./sub --root . --json",
        "ripr agent verify --root . '--root=./sub' --json",
        "ripr agent verify --root=. --json",
        "ripr agent verify '--root=.' --json",
        "ripr agent verify --root='.' --json",
    ] {
        assert_eq!(bind_portable_command(&root, command), None, "{command:?}");
    }
    // A quoted `#` is data, not a comment.
    assert!(
        bind_portable_command(&root, "ripr agent verify --root . --note '#1' --json")
            .is_some_and(|bound| !bound.contains("--root . "))
    );
}

/// #17999: a relative-but-not-`.` root, a foreign absolute root and every
/// `--root=<path>` spelling are withheld, on the same unquoted tokens
/// `command_payload_is_safe` reads. The selected workspace root itself (a
/// re-read bound command), `.`/`./` and a rootless command are kept.
#[test]
fn bind_portable_command_decides_every_root_spelling() -> Result<(), String> {
    let root = crate::testing::fixture_temp_dir().join("ripr-root-spellings");
    let inside = root.join("sub");
    let bound = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    for spelling in [".", "./", "'.'", "'./'"] {
        let command = format!("ripr agent verify --root {spelling} --json");
        assert_binds(
            &root,
            &command,
            &format!("ripr agent verify --root {bound} --json"),
        )?;
    }
    for command in [
        "ripr agent verify --root ./sub --json".to_string(),
        "ripr agent verify --root sub --json".to_string(),
        "ripr agent verify --root 'sub' --json".to_string(),
        "ripr agent verify --root=./sub --json".to_string(),
        "ripr agent verify --root=sub --json".to_string(),
        "ripr agent verify --root=./ --json".to_string(),
        "ripr agent verify '--root=./' --json".to_string(),
        // A native absolute path, quoted with the product's `shell_arg`: a bare
        // Windows path would lose its backslashes to the console tokenizer
        // (#19516). The product itself binds slash-form roots (`bound_root`).
        format!(
            "ripr agent verify --root {} --json",
            crate::agent::loop_commands::shell_arg(&inside.to_string_lossy())
        ),
        // A backslash elsewhere must not skip the decision.
        "ripr agent verify --note 'p\\q' --root ./sub --json".to_string(),
        "ripr agent verify --note 'p\\q' --root=sub --json".to_string(),
        "ripr agent verify --root ./sub --json > target/ripr/agent/v.json".to_string(),
    ] {
        assert!(
            command_payload_is_safe(&root, &command),
            "{command:?} must be payload-safe so withhold is the binder"
        );
        assert_eq!(bind_portable_command(&root, &command), None, "{command:?}");
    }
    // Rootless commands and quoted `--root ./sub` data stay as written.
    for command in [
        "ripr agent verify --json",
        "cargo test -p ripr gap",
        "ripr receipt write --gap G --verify-command 'ripr check --root ./sub' --status not_run",
    ] {
        assert_eq!(
            bind_portable_command(&root, command).as_deref(),
            Some(command),
            "{command:?}"
        );
    }
    Ok(())
}

/// #7054: mixed-quote `--root .` spellings unquote to a portable root in
/// `command_tokens` (so they pass `command_payload_is_safe`) but
/// `literal_token` cannot read them. Withhold rather than pass the unbound
/// route through. A plain `--root .` still binds.
#[test]
fn bind_portable_command_withholds_mixed_quote_root_spellings() -> Result<(), String> {
    let root = crate::testing::fixture_temp_dir().join("ripr-mixed-quote-root");
    let bound = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    assert_binds(
        &root,
        "ripr agent verify --root . --json",
        &format!("ripr agent verify --root {bound} --json"),
    )?;
    for command in [
        "ripr agent verify --root .'' --json",
        "ripr agent verify --root \".\"'' --json",
        "ripr agent verify \"--root\"'' . --json",
        // An unrelated `\` takes the early return that used to miss this
        // mixed-quote root and pass the unbound command through.
        "ripr agent verify --note 'path\\file' \"--root\"'' . --json",
    ] {
        assert!(
            command_payload_is_safe(&root, command),
            "{command:?} must be payload-safe so withhold is the binder, not the safety check"
        );
        assert_eq!(bind_portable_command(&root, command), None, "{command:?}");
    }
    // A relative root that is not `.` is withheld too (#17999), even beside
    // a backslash data argument.
    assert_eq!(
        bind_portable_command(
            &root,
            "ripr agent verify --note 'path\\file' --root sub --json",
        ),
        None,
    );
    Ok(())
}

fn assert_binds(root: &Path, command: &str, expected: &str) -> Result<(), String> {
    let once = bind_portable_command(root, command);
    if once.as_deref() != Some(expected) {
        return Err(format!(
            "{command:?} bound to {once:?}, expected {expected:?}"
        ));
    }
    let twice = bind_portable_command(root, expected);
    if twice.as_deref() != Some(expected) {
        return Err(format!(
            "binding is not idempotent: {expected:?} -> {twice:?}"
        ));
    }
    Ok(())
}

fn root() -> PathBuf {
    crate::testing::fixture_temp_dir().join(format!(
        "ripr-lsp-gap-validation-unit-{}",
        std::process::id()
    ))
}

static TEST_REPO_CONFIG: std::sync::LazyLock<crate::config::RiprConfig> =
    std::sync::LazyLock::new(crate::config::RiprConfig::default);
static TEST_ROOT: std::sync::LazyLock<PathBuf> = std::sync::LazyLock::new(|| {
    let path = root();
    assert!(
        std::fs::create_dir_all(&path).is_ok(),
        "create owned unit workspace"
    );
    path
});

fn context(enabled_languages: &[LanguageId]) -> GapArtifactValidationContext<'_> {
    GapArtifactValidationContext {
        root: &TEST_ROOT,
        enabled_languages,
        repo_config: &TEST_REPO_CONFIG,
    }
}

fn canonical_command_specs() -> Value {
    json!({
        "verify": {
            "schema_version": "1",
            "command_id": "ripr:agent:verify",
            "role": "verify",
            "execution_mode": "direct",
            "program": "ripr",
            "args": ["agent", "verify", "--root", ".", "--json"],
            "working_directory": ".",
            "env_set": [],
            "env_passthrough": [],
            "environment": "clean",
            "stdin": "null",
            "timeout_ms": 120000,
            "cancellation": "allowed",
            "network": "forbidden",
            "expected_result_parser": "declared_json",
            "expected_exit_codes": [0],
            "expected_writes": [],
            "cost_class": "unknown",
            "platforms": ["linux", "macos", "windows"],
            "human_display": "ripr agent verify --root . --json",
            "authority_boundary": "verification_route_only"
        },
        "receipt": {
            "schema_version": "1",
            "command_id": "ripr:agent:receipt",
            "role": "receipt",
            "execution_mode": "direct",
            "program": "ripr",
            "args": ["agent", "receipt", "--root", ".", "--json"],
            "working_directory": ".",
            "env_set": [],
            "env_passthrough": [],
            "environment": "clean",
            "stdin": "null",
            "timeout_ms": 120000,
            "cancellation": "allowed",
            "network": "forbidden",
            "expected_result_parser": "declared_json",
            "expected_exit_codes": [0],
            "expected_writes": [],
            "cost_class": "unknown",
            "platforms": ["linux", "macos", "windows"],
            "human_display": "ripr agent receipt --root . --json",
            "authority_boundary": "receipt_route_only"
        }
    })
}

fn first_action() -> Value {
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "first_useful_action",
        "root": ".",
        "status": "actionable",
        "selected": {
            "seam_id": "seam-1",
            "path": "src/pricing.rs",
            "line": 88
        },
        "target": {
            "file": "tests/pricing.rs",
            "related_test": "tests/pricing.rs::below_threshold"
        },
        "commands": {
            "verify": "ripr agent verify --root . --json",
            "receipt": "ripr agent receipt --root . --json",
            "command_specs": canonical_command_specs()
        }
    })
}

fn actionable_gaps_report() -> Value {
    stamped(unstamped_actionable_gaps_report())
}

fn unstamped_actionable_gaps_report() -> Value {
    let raw_finding = json!({
        "file": "src/pricing.rs",
        "line": 42,
        "kind": "weakly_exposed",
        "language": "rust",
        "language_status": "stable"
    });
    let repair_route = json!({
        "repair_kind": "add_boundary_assertion",
        "target_test_type": "boundary_discriminator",
        "assertion_shape": "assert_eq!(price(threshold, threshold), expected)"
    });
    let packet = json!({
        "canonical_gap_id": "gap:rust:pricing-boundary",
        "evidence_class": "predicate_boundary",
        "gap_state": "actionable",
        "actionability": "extend_related_test",
        "source_file": "src/pricing.rs",
        "primary_anchor": {
            "file": "src/pricing.rs",
            "line": 42
        },
        "repair_kind": "add_boundary_assertion",
        "target_test_type": "boundary_discriminator",
        "target_test": "tests/pricing.rs::below_threshold_has_no_discount",
        "assertion_shape": "assert_eq!(price(threshold, threshold), expected)",
        "repair_route": repair_route,
        "target_test_shape": "boundary_discriminator: assert_eq!(price(threshold, threshold), expected)",
        "recommended_repair": "Add the equality-boundary assertion.",
        "why": "Related tests reach the seam but miss equality at the threshold.",
        "related_test_or_observer": {
            "file": "tests/pricing.rs",
            "name": "below_threshold_has_no_discount",
            "line": 10
        },
        "verify_command": "ripr agent verify --root . --json",
        "repair_route_source": "canonical_item.repair_route",
        "verify_command_source": "canonical_item.verify_command",
        "receipt_command": "ripr agent receipt --root . --json",
        "receipt_command_or_path": "ripr agent receipt --root . --json",
        "command_specs": canonical_command_specs(),
        "receipt_source": "canonical_item.receipt_command",
        "public_projection_eligible": true,
        "projection_exclusion_reasons": [],
        "raw_evidence_refs": [raw_finding.clone()],
        "raw_findings": [raw_finding],
        "confidence_basis": "static_only",
        "must_not_change": [
            "Do not infer actionability from raw static class."
        ],
        "allowed_edit_surface": [
            "tests/pricing.rs"
        ]
    });
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "report": "actionable-gaps",
        "scope": "repo",
        "status": "advisory",
        "source_report": "target/ripr/reports/lane1-evidence-audit.json",
        "summary": {
            "actionable_gaps": 1,
            "packets_emitted": 1,
            "public_projection_eligible_packets": 1,
            "public_projection_excluded_packets": 0
        },
        "run_limitations": [],
        "packets": [packet],
        "must_not_infer": [
            "do not claim mutation execution or runtime proof from this packet"
        ]
    })
}

/// Attach the producer's `source_subject` stamp (#4544). Fixture files are
/// absent under the fixture roots, so the stamp records `null` digests
/// and stays current until a test creates, edits, or deletes one.
fn stamped(artifact: Value) -> Value {
    crate::output::gap_source_subject::with_source_subject_for_test(&TEST_ROOT, artifact)
}

fn temp_root(label: &str) -> Result<PathBuf, String> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|err| format!("system time before epoch: {err}"))?;
    Ok(crate::testing::fixture_temp_dir().join(format!(
        "ripr-lsp-gap-artifacts-{label}-{}-{}",
        std::process::id(),
        now.as_nanos()
    )))
}

fn preview_gap_ledger() -> Value {
    stamped(unstamped_preview_gap_ledger())
}

fn unstamped_preview_gap_ledger() -> Value {
    json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "gap_decision_ledger",
        "root": ".",
        "status": "advisory",
        "records": [
            {
                "gap_id": "gap:py:pricing",
                "canonical_gap_id": "gap:py:pricing",
                "kind": "MissingBoundaryAssertion",
                "language": "python",
                "language_status": "preview",
                "gap_state": "actionable",
                "repairability": "repairable",
                "static_limit_kind": "missing_import_graph",
                "repair_route": {
                    "route_kind": "AddBoundaryAssertion",
                    "target_file": "tests/test_pricing.py",
                    "related_test": "tests/test_pricing.py::test_discount_boundary"
                },
                "verification_commands": [
                    "ripr agent verify --root . --json"
                ],
                "receipt_command": "ripr agent receipt --root . --json",
                "projection_eligibility": {
                    "lsp_diagnostic": {
                        "eligible": true,
                        "reason": "local_file_scope"
                    }
                }
            }
        ]
    })
}

fn no_action_gap_record() -> Value {
    json!({
        "gap_id": "gap:rust:observed",
        "canonical_gap_id": "gap:rust:observed",
        "kind": "NoActionAlreadyObserved",
        "language": "rust",
        "language_status": "stable",
        "scope": "repo_scoped",
        "evidence_class": "already_observed",
        "gap_state": "already_observed",
        "policy_state": "resolved",
        "repairability": "no_action",
        "projection_eligibility": {
            "lsp_diagnostic": {
                "eligible": false,
                "reason": "no_user_repair_needed"
            }
        }
    })
}

#[test]
#[cfg(feature = "lang-python")]
fn gap_artifact_carries_nested_verify_cwd_for_top_packet() -> Result<(), String> {
    let mut nested = unstamped_preview_gap_ledger();
    nested["records"][0]["verify_cwd"] = json!("py");
    let validated = validate_gap_artifact(
        &stamped(nested),
        &context(&[LanguageId::Rust, LanguageId::Python]),
    )
    .map_err(|err| format!("{err:?}"))?;
    assert_eq!(validated.verify_cwd(), Some("py"));

    let root_level = validate_gap_artifact(
        &preview_gap_ledger(),
        &context(&[LanguageId::Rust, LanguageId::Python]),
    )
    .map_err(|err| format!("{err:?}"))?;
    assert_eq!(root_level.verify_cwd(), None);
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn gap_artifact_state_helpers_classify_status_preview_and_static_limits() -> Result<(), String> {
    let artifact = preview_gap_ledger();
    let mut validated =
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python]))
            .map_err(|err| format!("{err:?}"))?;

    assert!(validated.is_actionable_gap());
    assert!(!validated.is_no_action_gap());
    assert!(validated.is_preview());
    assert!(validated.has_static_limit());

    for status in [
        "already_improved",
        "baseline_only",
        "no_actionable_seam",
        "suppressed",
        "acknowledged",
        "waived",
    ] {
        validated.common_mut().gap_state = Some(status.to_string());
        assert!(validated.is_no_action_gap(), "{status}");
        assert!(!validated.is_actionable_gap(), "{status}");
    }

    validated.common_mut().gap_state = Some("unchanged_after_attempt".to_string());
    assert!(!validated.is_no_action_gap());
    assert!(!validated.is_actionable_gap());

    validated.common_mut().language_status = Some(LanguageStatus::Stable);
    assert!(!validated.is_preview());
    validated.common_mut().static_limit_kinds.clear();
    validated.common_mut().has_text_static_limit = false;
    assert!(!validated.has_static_limit());
    validated.common_mut().has_text_static_limit = true;
    assert!(validated.has_static_limit());
    Ok(())
}

#[test]
fn rejection_kind_strings_cover_fail_closed_reasons() {
    let cases = [
        (
            GapArtifactRejection::DisabledLanguage("python".to_string()),
            "disabled_language",
        ),
        (
            GapArtifactRejection::MalformedArtifact("bad artifact"),
            "malformed_artifact",
        ),
        (
            GapArtifactRejection::MalformedCommandPayload("bad command".to_string()),
            "malformed_command_payload",
        ),
        (GapArtifactRejection::MissingIdentity, "missing_identity"),
        (
            GapArtifactRejection::OutOfWorkspacePath("../outside.py".to_string()),
            "out_of_workspace_path",
        ),
        (GapArtifactRejection::StaleArtifact, "stale_artifact"),
        (
            GapArtifactRejection::StaleSubject("src/lib.rs".to_string()),
            "stale_subject",
        ),
        (
            GapArtifactRejection::UnverifiableSubject("source_subject_missing"),
            "unverifiable_subject",
        ),
        (
            GapArtifactRejection::UnavailableLanguage("python".to_string()),
            "unavailable_language",
        ),
        (
            GapArtifactRejection::UnsupportedSchema("9.9".to_string()),
            "unsupported_schema",
        ),
        (
            GapArtifactRejection::UnsupportedStaticLimitKind("runtime_magic".to_string()),
            "unsupported_static_limit_kind",
        ),
        (
            GapArtifactRejection::UnsupportedKind("unknown".to_string()),
            "unsupported_kind",
        ),
        (
            GapArtifactRejection::WrongRoot("/other/workspace".to_string()),
            "wrong_root",
        ),
    ];

    for (rejection, expected) in cases {
        assert_eq!(rejection.as_str(), expected);
    }
}

#[test]
fn first_useful_action_validates_read_only_projection_inputs() -> Result<(), String> {
    let artifact = first_action();
    let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;

    assert_eq!(validated.kind(), GapArtifactKind::FirstUsefulAction);
    assert_eq!(validated.root(), Some("."));
    assert_eq!(validated.identities()[0].seam_id.as_deref(), Some("seam-1"));
    assert_eq!(validated.gap_state(), Some("actionable"));
    assert_eq!(validated.related_paths().len(), 3);
    assert_eq!(validated.verify_commands().len(), 1);
    assert_eq!(validated.receipt_commands().len(), 1);
    assert_eq!(validated.verify_command_specs().len(), 1);
    assert_eq!(validated.receipt_command_specs().len(), 1);
    Ok(())
}

#[test]
fn first_useful_action_with_the_producers_verify_redirect_validates() -> Result<(), String> {
    // The first-useful-action producer (#4306) writes this exact verify
    // string; before #4758 the whole artifact was rejected as
    // `malformed_command_payload`. The root comes from `temp_root`
    // (#4921): a real absolute root on every host, where the previous
    // `/workspace` literal is drive-relative (not absolute) on Windows
    // and the producer's anchored redirect was refused.
    let workspace = temp_root("first-useful-redirect")?;
    let workspace_text = crate::agent::loop_commands::display_path(&workspace);
    let mut artifact = first_action();
    artifact["root"] = json!(workspace_text.as_str());
    artifact["commands"]["verify"] = json!(crate::agent::loop_commands::agent_verify_command(
        &workspace_text,
        crate::agent::loop_commands::WORKFLOW_BEFORE_SNAPSHOT_ARTIFACT,
        crate::agent::loop_commands::WORKFLOW_AFTER_SNAPSHOT_ARTIFACT,
        Some(crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT),
    ));
    let context = GapArtifactValidationContext {
        root: &workspace,
        enabled_languages: &[LanguageId::Rust],
        repo_config: &TEST_REPO_CONFIG,
    };
    let validated = validate_gap_artifact(&artifact, &context).map_err(|err| format!("{err:?}"))?;
    assert_eq!(validated.kind(), GapArtifactKind::FirstUsefulAction);
    assert!(validated.verify_commands()[0].contains(" > "));

    artifact["commands"]["verify"] =
        json!("ripr agent verify --root . --json > /elsewhere/target/ripr/v.json");
    assert!(matches!(
        validate_gap_artifact(&artifact, &context),
        Err(GapArtifactRejection::MalformedCommandPayload(_))
    ));
    Ok(())
}

#[test]
fn actionable_gaps_report_validates_read_only_queue_inputs() -> Result<(), String> {
    let artifact = actionable_gaps_report();
    let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;

    assert_eq!(validated.kind(), GapArtifactKind::ActionableGaps);
    assert_eq!(
        validated.identities()[0].canonical_gap_id.as_deref(),
        Some("gap:rust:pricing-boundary")
    );
    assert_eq!(validated.language(), Some(LanguageId::Rust));
    assert_eq!(validated.language_status(), Some(LanguageStatus::Stable));
    assert_eq!(validated.gap_state(), Some("actionable"));
    assert!(validated.is_actionable_gap());
    assert!(validated.is_safe_projection_input());
    assert_eq!(validated.verify_commands().len(), 1);
    assert_eq!(validated.receipt_commands().len(), 1);
    assert_eq!(validated.verify_command_specs().len(), 1);
    assert_eq!(validated.receipt_command_specs().len(), 1);
    assert!(
        validated
            .related_paths()
            .iter()
            .any(|path| path == "tests/pricing.rs::below_threshold_has_no_discount")
    );
    Ok(())
}

#[test]
fn typed_command_specs_are_validated_before_projection() -> Result<(), String> {
    let command: CommandSpec = serde_json::from_value(json!({
        "schema_version": "1",
        "command_id": "cmd:verify:pricing",
        "role": "verify",
        "execution_mode": "direct",
        "program": "cargo",
        "args": ["test", "-p", "pricing"],
        "working_directory": ".",
        "env_set": [],
        "env_passthrough": [],
        "environment": "declared",
        "stdin": "null",
        "timeout_ms": 120000,
        "cancellation": "allowed",
        "network": "forbidden",
        "expected_result_parser": "exit_code",
        "expected_exit_codes": [0],
        "expected_writes": ["target/**"],
        "cost_class": "compile_or_test",
        "platforms": ["linux"],
        "human_display": "cargo test -p pricing",
        "authority_boundary": "verification_route_only"
    }))
    .map_err(|error| error.to_string())?;
    command.validate().map_err(|error| error.to_string())?;
    let encoded = serde_json::to_value(&command).map_err(|error| error.to_string())?;
    let decoded: CommandSpec =
        serde_json::from_value(encoded).map_err(|error| error.to_string())?;
    if decoded != command {
        return Err("typed command spec changed during JSON round trip".to_string());
    }
    if decoded.args.get(2).map(String::as_str) != Some("pricing") {
        return Err("argument boundary was not preserved".to_string());
    }

    let artifact = actionable_gaps_report();
    let mut valid = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|error| format!("{error:?}"))?;
    *valid
        .verify_command_specs_mut()
        .ok_or_else(|| "actionable gaps omitted verify command specs".to_string())? =
        vec![command.clone()];
    if !valid.is_safe_projection_input() {
        return Err("valid typed command spec was rejected".to_string());
    }

    let mut invalid_command = command;
    invalid_command.program.clear();
    *valid
        .receipt_command_specs_mut()
        .ok_or_else(|| "actionable gaps omitted receipt command specs".to_string())? =
        vec![invalid_command];
    if valid.is_safe_projection_input() {
        return Err("invalid typed command spec was accepted".to_string());
    }

    let mut mismatched = actionable_gaps_report();
    let role = mismatched
        .get_mut("packets")
        .and_then(Value::as_array_mut)
        .and_then(|packets| packets.get_mut(0))
        .and_then(Value::as_object_mut)
        .and_then(|packet| packet.get_mut("command_specs"))
        .and_then(Value::as_object_mut)
        .and_then(|specs| specs.get_mut("verify"))
        .and_then(Value::as_object_mut)
        .and_then(|spec| spec.get_mut("role"));
    let Some(role) = role else {
        return Err("actionable fixture lost verify command spec role".to_string());
    };
    *role = Value::String("receipt".to_string());
    if !matches!(
        validate_gap_artifact(&mismatched, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedCommandPayload(_))
    ) {
        return Err("role-mismatched typed command spec was accepted".to_string());
    }
    Ok(())
}

#[test]
fn command_specs_container_must_be_an_object() -> Result<(), String> {
    let artifact = json!({"command_specs": "not-an-object"});
    let rejection = match command_specs_from_value(Some(&artifact)) {
        Ok(_) => return Err("scalar command_specs container was accepted".to_string()),
        Err(rejection) => rejection,
    };
    if !matches!(
        rejection,
        GapArtifactRejection::MalformedCommandPayload(ref message)
            if message == "command_specs must be an object"
    ) {
        return Err(format!("unexpected rejection: {rejection:?}"));
    }
    Ok(())
}

#[test]
fn producer_command_specs_are_safe_for_action_projection() -> Result<(), String> {
    let artifact = actionable_gaps_report();
    let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|error| format!("producer specs were rejected: {error:?}"))?;
    let projected = command_specs_for_projection(Path::new("/workspace"), &validated)
        .ok_or_else(|| "producer specs were omitted".to_string())?;
    if projected["verify"]["command_id"] != "ripr:agent:verify"
        || projected["receipt"]["command_id"] != "ripr:agent:receipt"
    {
        return Err(format!("unexpected projected specs: {projected}"));
    }

    let mut multiple = validated.clone();
    let verify_spec = multiple
        .verify_command_specs()
        .first()
        .cloned()
        .ok_or_else(|| "validated artifact omitted verify command spec".to_string())?;
    let receipt_spec = multiple
        .receipt_command_specs()
        .first()
        .cloned()
        .ok_or_else(|| "validated artifact omitted receipt command spec".to_string())?;
    multiple
        .verify_command_specs_mut()
        .ok_or_else(|| "validated artifact omitted verify command specs".to_string())?
        .push(verify_spec);
    multiple
        .receipt_command_specs_mut()
        .ok_or_else(|| "validated artifact omitted receipt command specs".to_string())?
        .push(receipt_spec);
    let projected_multiple = command_specs_for_projection(Path::new("/workspace"), &multiple)
        .ok_or_else(|| "multiple producer specs were omitted".to_string())?;
    if !projected_multiple["verify"].is_array() || !projected_multiple["receipt"].is_array() {
        return Err(format!(
            "multiple producer specs were not arrays: {projected_multiple}"
        ));
    }

    let mut empty = validated.clone();
    empty
        .verify_command_specs_mut()
        .ok_or_else(|| "validated artifact omitted verify command specs".to_string())?
        .clear();
    empty
        .receipt_command_specs_mut()
        .ok_or_else(|| "validated artifact omitted receipt command specs".to_string())?
        .clear();
    if command_specs_for_projection(Path::new("/workspace"), &empty).is_some() {
        return Err("empty producer specs were projected".to_string());
    }

    let mut invalid = validated.clone();
    invalid
        .verify_command_specs_mut()
        .ok_or_else(|| "validated artifact omitted verify command specs".to_string())?
        .first_mut()
        .ok_or_else(|| "validated artifact omitted verify command spec".to_string())?
        .program
        .clear();
    if command_specs_for_projection(Path::new("/workspace"), &invalid).is_some() {
        return Err("invalid producer spec was projected".to_string());
    }

    let mut mismatched = validated;
    mismatched
        .receipt_command_specs_mut()
        .ok_or_else(|| "validated artifact omitted receipt command specs".to_string())?
        .first_mut()
        .ok_or_else(|| "validated artifact omitted receipt command spec".to_string())?
        .role = crate::domain::CommandRole::Verify;
    if command_specs_for_projection(Path::new("/workspace"), &mismatched).is_some() {
        return Err("role-mismatched producer spec was projected".to_string());
    }
    Ok(())
}

/// #4001: a typed route offered by the editor shows the selected workspace
/// root and keeps its portable argv. A display the editor cannot bind drops
/// the typed routes instead of showing one of them.
#[test]
fn projected_command_specs_bind_their_display_and_keep_the_route() -> Result<(), String> {
    let validated = validate_gap_artifact(&actionable_gaps_report(), &context(&[LanguageId::Rust]))
        .map_err(|error| format!("producer specs were rejected: {error:?}"))?;
    let root = Path::new("/work space");
    let projected = command_specs_for_projection(root, &validated)
        .ok_or_else(|| "producer specs were omitted".to_string())?;
    let bound = crate::agent::loop_commands::shell_arg(&crate::agent::loop_commands::bound_root(
        &root.to_string_lossy(),
    ));
    for (role, recorded) in [
        ("verify", validated.verify_command_specs()),
        ("receipt", validated.receipt_command_specs()),
    ] {
        let spec: CommandSpec = serde_json::from_value(projected[role].clone())
            .map_err(|error| format!("projected {role} spec does not parse: {error}"))?;
        assert_eq!(
            spec.display,
            format!("ripr agent {role} --root {bound} --json")
        );
        assert!(spec.same_route(&recorded[0]), "{spec:?}");
    }

    for refused in [
        "ripr agent receipt --root /elsewhere --json",
        "ripr agent receipt --root . --json; echo injected",
    ] {
        let mut unbindable = validated.clone();
        unbindable
            .receipt_command_specs_mut()
            .and_then(|specs| specs.first_mut())
            .ok_or_else(|| "validated artifact omitted receipt command spec".to_string())?
            .display = refused.to_string();
        assert_eq!(
            command_specs_for_projection(root, &unbindable),
            None,
            "{refused}"
        );
    }
    Ok(())
}

#[test]
fn actionable_gaps_report_allows_empty_no_action_queue() -> Result<(), String> {
    let artifact = stamped(json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "report": "actionable-gaps",
        "scope": "repo",
        "status": "advisory",
        "summary": {
            "actionable_gaps": 0,
            "packets_emitted": 0,
            "public_projection_eligible_packets": 0,
            "public_projection_excluded_packets": 0
        },
        "run_limitations": [],
        "packets": []
    }));

    let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;

    assert_eq!(validated.kind(), GapArtifactKind::ActionableGaps);
    assert!(validated.identities().is_empty());
    assert_eq!(validated.gap_state(), Some("no_actionable_seam"));
    assert!(validated.is_no_action_gap());
    assert!(validated.is_safe_projection_input());
    Ok(())
}

#[test]
fn actionable_gaps_report_rejects_empty_queue_without_completed_summary() {
    let artifact = json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "report": "actionable-gaps",
        "scope": "repo",
        "status": "advisory",
        "run_limitations": [],
        "packets": []
    });

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "empty actionable-gaps report must carry completed zero-count summary"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_limited_run_artifacts() {
    let mut artifact = actionable_gaps_report();
    artifact["run_limitations"] = json!([
        {
            "category": "lane1_repo_exposure_timeout",
            "phase": "repo_exposure_generation",
            "repair_route": "inspect repo-exposure latency trace"
        }
    ]);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable-gaps report must not carry run_limitations for editor projection"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_limited_runtime_status_without_run_limitations() {
    let mut artifact = actionable_gaps_report();
    artifact["run_status"] = json!("limited_stale_input");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable-gaps report runtime_status must be full and downstream-consumable for editor projection"
        ))
    );

    artifact["run_status"] = json!("full");
    artifact["runtime_status"] = json!({
        "state": "limited_large_cache_skip",
        "phase": "repo_seam_facts_cache",
        "downstream_consumable": false,
        "repair_route": "cargo xtask cache report && cargo xtask cache gc --dry-run"
    });

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable-gaps report runtime_status must be full and downstream-consumable for editor projection"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_actionable_packet_without_identity() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["canonical_gap_id"] = json!(null);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry canonical_gap_id"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_actionable_packet_without_canonical_gap_id_even_with_seam_id() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["canonical_gap_id"] = json!(null);
    artifact["packets"][0]["seam_id"] = json!("fallback-seam-id");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry canonical_gap_id"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_projection_excluded_actionable_packets() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["repair_route_source"] = json!("missing");
    artifact["packets"][0]["public_projection_eligible"] = json!(false);
    artifact["packets"][0]["projection_exclusion_reasons"] = json!(["missing_repair_route"]);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry canonical repair_route_source"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_public_projection_exclusion_reasons() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["public_projection_eligible"] = json!(true);
    artifact["packets"][0]["projection_exclusion_reasons"] = json!(["missing_receipt_path"]);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must not carry projection_exclusion_reasons"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_cross_language_target_unresolved_packet() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["public_projection_eligible"] = json!(false);
    artifact["packets"][0]["projection_exclusion_reasons"] =
        json!(["cross_language_target_unresolved"]);
    artifact["packets"][0]["allowed_edit_surface"] = json!([]);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must be public_projection_eligible"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_repair_guidance() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["repair_kind"] = json!("repair_route_unknown");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry repair_kind"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_structured_repair_route() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["repair_route"] = json!(null);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry structured repair_route"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_receipt_command_or_path() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["receipt_command_or_path"] = json!(null);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry receipt_command_or_path"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_verify_command() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["verify_command"] = json!("verify_command_unknown");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry verify_command"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_target_test_shape() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["target_test_shape"] = json!(null);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry target_test_shape"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_receipt_command() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["receipt_command"] = json!(null);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry receipt_command"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_related_context() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["related_test_or_observer"] = json!(null);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry typed related_test_or_observer"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_related_context_without_typed_target() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["related_test_or_observer"] = json!("input that reaches the branch");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry typed related_test_or_observer"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_must_not_change() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["must_not_change"] = json!([]);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry must_not_change"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_allowed_edit_surface() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["allowed_edit_surface"] = json!([]);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry allowed_edit_surface"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_raw_evidence_refs() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["raw_evidence_refs"] = json!([]);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry raw_evidence_refs"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_malformed_raw_evidence_refs() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["raw_evidence_refs"] = json!([{}]);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry raw_evidence_refs"
        ))
    );

    artifact["packets"][0]["raw_evidence_refs"] = json!(["placeholder"]);
    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry raw_evidence_refs"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_compound_verify_command() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["verify_command"] =
        json!("ripr agent verify --root . --json; cargo test");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedCommandPayload(
            "ripr agent verify --root . --json; cargo test".to_string()
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_confidence_basis() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["confidence_basis"] = json!(null);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry confidence_basis"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_missing_related_test_or_observer() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["related_test_or_observer"] = json!(null);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry typed related_test_or_observer"
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_placeholder_guidance_fields() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["confidence_basis"] = json!("unknown");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry confidence_basis"
        ))
    );

    artifact["packets"][0]["confidence_basis"] = json!("confidence_basis_unknown");
    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry confidence_basis"
        ))
    );

    artifact["packets"][0]["confidence_basis"] = json!("static_only");
    artifact["packets"][0]["receipt_command"] = json!("receipt_command_unknown");
    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedArtifact(
            "actionable packet must carry receipt_command"
        ))
    );
}

#[test]
#[cfg(feature = "lang-python")]
fn actionable_gaps_report_rejects_disabled_language_in_later_packet() -> Result<(), String> {
    let mut artifact = actionable_gaps_report();
    let python_packet = json!({
        "canonical_gap_id": "gap:python:pricing-boundary",
        "evidence_class": "predicate_boundary",
        "gap_state": "actionable",
        "actionability": "extend_related_test",
        "language": "python",
        "language_status": "preview",
        "source_file": "src/pricing.py",
        "repair_kind": "add_boundary_assertion",
        "target_test_type": "boundary_discriminator",
        "target_test": "tests/test_pricing.py::test_boundary",
        "assertion_shape": "assert price(threshold, threshold) == expected",
        "repair_route": {
            "repair_kind": "add_boundary_assertion",
            "target_test_type": "boundary_discriminator",
            "assertion_shape": "assert price(threshold, threshold) == expected"
        },
        "verify_command": "ripr agent verify --root . --json",
        "repair_route_source": "canonical_item.repair_route",
        "verify_command_source": "canonical_item.verify_command",
        "receipt_command_or_path": "ripr agent receipt --root . --json",
        "receipt_source": "canonical_item.receipt_command",
        "public_projection_eligible": true,
        "projection_exclusion_reasons": [],
        "confidence_basis": "static_only"
    });
    artifact["packets"]
        .as_array_mut()
        .ok_or_else(|| "packets fixture must be an array".to_string())?
        .push(python_packet);

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::DisabledLanguage("python".to_string()))
    );
    Ok(())
}

#[test]
fn actionable_gaps_report_rejects_unsafe_related_path() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["source_file"] = json!("../outside.rs");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::OutOfWorkspacePath(
            "../outside.rs".to_string()
        ))
    );
}

#[test]
fn actionable_gaps_report_rejects_unsafe_verify_command() {
    let mut artifact = actionable_gaps_report();
    artifact["packets"][0]["verify_command"] = json!("ripr agent verify --root ../outside --json");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedCommandPayload(
            "ripr agent verify --root ../outside --json".to_string()
        ))
    );
}

#[test]
#[cfg(feature = "lang-python")]
fn preview_gap_ledger_validates_only_when_language_is_enabled() -> Result<(), String> {
    let artifact = preview_gap_ledger();
    let disabled = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]));
    assert_eq!(
        disabled,
        Err(GapArtifactRejection::DisabledLanguage("python".to_string()))
    );

    let enabled =
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python]))
            .map_err(|err| format!("{err:?}"))?;
    assert_eq!(enabled.kind(), GapArtifactKind::GapDecisionLedger);
    assert_eq!(enabled.language(), Some(LanguageId::Python));
    assert_eq!(enabled.language_status(), Some(LanguageStatus::Preview));
    assert_eq!(
        enabled.static_limit_kinds(),
        ["missing_import_graph".to_string()]
    );
    assert_eq!(
        enabled.identities()[0].canonical_gap_id.as_deref(),
        Some("gap:py:pricing")
    );
    Ok(())
}

#[test]
#[cfg(feature = "lang-typescript")]
fn javascript_preview_gap_ledger_is_enabled_by_typescript_adapter() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["gap_id"] = json!("gap:js:pricing");
    artifact["records"][0]["canonical_gap_id"] = json!("gap:js:pricing");
    artifact["records"][0]["language"] = json!("javascript");

    let disabled = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]));
    assert_eq!(
        disabled,
        Err(GapArtifactRejection::DisabledLanguage(
            "javascript".to_string()
        ))
    );

    let enabled = validate_gap_artifact(
        &artifact,
        &context(&[LanguageId::Rust, LanguageId::TypeScript]),
    )
    .map_err(|err| format!("{err:?}"))?;
    assert_eq!(enabled.language(), Some(LanguageId::JavaScript));
    assert_eq!(enabled.language_status(), Some(LanguageStatus::Preview));
    assert_eq!(
        enabled.identities()[0].canonical_gap_id.as_deref(),
        Some("gap:js:pricing")
    );
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn gap_ledger_summary_uses_all_records_for_actionability_and_preview_status() -> Result<(), String>
{
    let mut artifact = preview_gap_ledger();
    artifact["records"]
        .as_array_mut()
        .ok_or_else(|| "expected records array".to_string())?
        .insert(0, no_action_gap_record());

    let validated =
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python]))
            .map_err(|err| format!("{err:?}"))?;

    assert_eq!(validated.identities().len(), 2);
    assert_eq!(validated.gap_state(), Some("actionable"));
    assert!(validated.is_actionable_gap());
    assert!(validated.is_preview());
    Ok(())
}

#[test]
fn gap_ledger_summary_reports_no_action_only_when_all_records_are_no_action() -> Result<(), String>
{
    let artifact = stamped(json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "gap_decision_ledger",
        "root": ".",
        "status": "advisory",
        "records": [
            no_action_gap_record(),
            {
                "gap_id": "gap:rust:suppressed",
                "canonical_gap_id": "gap:rust:suppressed",
                "kind": "MissingBoundaryAssertion",
                "language": "rust",
                "language_status": "stable",
                "scope": "repo_scoped",
                "evidence_class": "predicate_boundary",
                "gap_state": "suppressed",
                "policy_state": "suppressed",
                "repairability": "repairable",
                "projection_eligibility": {
                    "lsp_diagnostic": {
                        "eligible": false,
                        "reason": "suppressed"
                    }
                }
            }
        ]
    }));

    let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;

    assert_eq!(validated.gap_state(), Some("no_actionable_seam"));
    assert!(validated.is_no_action_gap());
    assert!(!validated.is_actionable_gap());
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn gap_ledger_validation_checks_languages_for_every_record() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"]
        .as_array_mut()
        .ok_or_else(|| "expected records array".to_string())?
        .insert(0, no_action_gap_record());

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::DisabledLanguage("python".to_string()))
    );
    Ok(())
}

#[test]
fn validation_rejects_wrong_root() {
    let mut artifact = first_action();
    artifact["root"] = json!("/other/workspace");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::WrongRoot(
            "/other/workspace".to_string()
        ))
    );
}

#[test]
fn validation_rejects_unsupported_schema() {
    let mut artifact = first_action();
    artifact["schema_version"] = json!("9.9");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::UnsupportedSchema("9.9".to_string()))
    );
}

#[test]
fn validation_rejects_missing_identity() {
    let mut artifact = first_action();
    artifact["selected"] = json!({"path": "src/pricing.rs"});

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MissingIdentity)
    );
}

#[test]
fn validation_rejects_stale_artifact() {
    let mut artifact = first_action();
    artifact["status"] = json!("stale");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::StaleArtifact)
    );
}

#[test]
fn validation_rejects_out_of_workspace_related_paths() {
    let mut artifact = first_action();
    artifact["target"]["file"] = json!("../outside.rs");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::OutOfWorkspacePath(
            "../outside.rs".to_string()
        ))
    );
}

#[test]
fn validation_rejects_malformed_command_payloads() {
    let mut artifact = first_action();
    artifact["commands"]["verify"] = json!("ripr agent verify --root ../outside --json");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust])),
        Err(GapArtifactRejection::MalformedCommandPayload(
            "ripr agent verify --root ../outside --json".to_string()
        ))
    );
}

#[test]
#[cfg(feature = "lang-python")]
fn validation_rejects_unregistered_static_limit_kind() {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["static_limit_kind"] = json!("runtime_magic");

    assert_eq!(
        validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python])),
        Err(GapArtifactRejection::UnsupportedStaticLimitKind(
            "runtime_magic".to_string()
        ))
    );
}

/// The ledger this same build writes for a TypeScript project must load; the
/// refusal told the user to upgrade ripr.
#[test]
#[cfg(feature = "lang-typescript")]
fn validation_accepts_the_static_limits_the_ledger_writes_for_typescript() -> Result<(), String> {
    use crate::output::gap_decision_ledger::{
        TYPESCRIPT_PACKET_NOT_DELEGATABLE_STATIC_LIMIT_KIND, TYPESCRIPT_PREVIEW_STATIC_LIMIT_KIND,
    };
    for kind in [
        TYPESCRIPT_PREVIEW_STATIC_LIMIT_KIND,
        TYPESCRIPT_PACKET_NOT_DELEGATABLE_STATIC_LIMIT_KIND,
    ] {
        let mut artifact = preview_gap_ledger();
        artifact["records"][0]["language"] = json!("typescript");
        artifact["records"][0]["static_limit_kind"] = json!(kind);
        validate_gap_artifact(
            &artifact,
            &context(&[LanguageId::Rust, LanguageId::TypeScript]),
        )
        .map_err(|error| format!("{kind}: {error:?}"))?;
    }
    Ok(())
}

#[test]
fn static_limit_validation_accepts_go_wire_values_and_rejects_aliases() {
    let mut artifact = json!({"records": [{}]});
    for kind in StaticLimitKind::ALL {
        let token = kind.as_str();
        if token.starts_with("go_") {
            artifact["records"][0]["static_limit_kind"] = json!(token);
            assert_eq!(validate_static_limits(&artifact), Ok(()), "{token}");
        }
    }
    artifact["records"][0]["static_limit_kind"] = json!("go_test_main_gate");
    assert_eq!(
        validate_static_limits(&artifact),
        Err(GapArtifactRejection::UnsupportedStaticLimitKind(
            "go_test_main_gate".into()
        ))
    );
}

#[test]
fn validation_accepts_rust_integration_public_api_static_limit_kind() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["language"] = json!("rust");
    artifact["records"][0]["language_status"] = json!("stable");
    artifact["records"][0]["static_limit_kind"] =
        json!("rust_integration_public_api_path_unresolved");

    validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-typescript")]
fn validation_accepts_typescript_workspace_read_limit() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["language"] = json!("typescript");
    artifact["records"][0]["language_status"] = json!("preview");
    artifact["records"][0]["static_limit_kind"] = json!("typescript_workspace_read_limited");

    let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::TypeScript]))
        .map_err(|err| format!("{err:?}"))?;
    assert!(validated.has_static_limit());
    Ok(())
}

#[test]
fn validation_accepts_rust_macro_wrapped_test_call_static_limit_kind() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["language"] = json!("rust");
    artifact["records"][0]["language_status"] = json!("stable");
    artifact["records"][0]["static_limit_kind"] = json!("rust_macro_wrapped_test_call_unresolved");

    validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;
    Ok(())
}

#[test]
fn validation_accepts_rust_macro_wrapped_assertion_static_limit_kind() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["language"] = json!("rust");
    artifact["records"][0]["language_status"] = json!("stable");
    artifact["records"][0]["static_limit_kind"] = json!("rust_macro_wrapped_assertion_unresolved");

    validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;
    Ok(())
}

#[test]
fn validation_accepts_rust_value_propagation_static_limit_kind() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["language"] = json!("rust");
    artifact["records"][0]["language_status"] = json!("stable");
    artifact["records"][0]["static_limit_kind"] = json!("rust_value_propagation_unresolved");

    validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;
    Ok(())
}

#[test]
fn validation_accepts_rust_subprocess_binary_static_limit_kind() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["language"] = json!("rust");
    artifact["records"][0]["language_status"] = json!("stable");
    artifact["records"][0]["static_limit_kind"] = json!("rust_subprocess_binary_reach_unresolved");

    validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;
    Ok(())
}

#[test]
#[cfg(feature = "lang-python")]
fn validation_accepts_python_transitive_reach_static_limit_kind() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["static_limit_kind"] = json!("python_transitive_reach_unresolved");

    validate_gap_artifact(&artifact, &context(&[LanguageId::Rust, LanguageId::Python]))
        .map_err(|err| format!("{err:?}"))?;
    Ok(())
}

#[test]
fn validation_accepts_wrapper_error_binding_static_limit_kind() -> Result<(), String> {
    let mut artifact = preview_gap_ledger();
    artifact["records"][0]["language"] = json!("rust");
    artifact["records"][0]["language_status"] = json!("stable");
    artifact["records"][0]["static_limit_kind"] = json!("wrapper_error_binding_unresolved");

    validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;
    Ok(())
}

#[test]
fn evidence_record_validates_text_static_limits_without_parsing_action_semantics()
-> Result<(), String> {
    let artifact = json!({
        "schema_version": "0.1",
        "seam_id": "seam-2",
        "canonical_gap_id": "gap:rust:seam-2",
        "language": "rust",
        "language_status": "stable",
        "location": {
            "file": "src/lib.rs",
            "line": 12
        },
        "canonical_item": {
            "gap_state": "static_limitation",
            "verify_command": "ripr agent verify --root . --json"
        },
        "evidence_path": {},
        "static_limit_detail": "helper indirection hides the observed value"
    });

    let validated = validate_gap_artifact(&artifact, &context(&[LanguageId::Rust]))
        .map_err(|err| format!("{err:?}"))?;
    assert_eq!(validated.kind(), GapArtifactKind::EvidenceRecord);
    assert!(validated.has_text_static_limit());
    assert!(validated.static_limit_kinds().is_empty());
    Ok(())
}

#[test]
fn command_root_accepts_quoted_workspace_path() {
    let workspace = root().join("quoted workspace");
    let command = format!(
        "ripr agent verify --root \"{}\" --json",
        workspace.display()
    );

    assert!(command_payload_is_safe(&workspace, &command));
}

#[test]
fn command_payload_refuses_substitution_metacharacters() {
    let workspace = root();

    for command in [
        "cargo test $(id)",
        "cargo test $HOME",
        "pytest tests/test_pricing.py (id",
        "cargo test foo)",
        "cargo test foo\0bar",
        // Unterminated span: the `(` is not quoted.
        "cargo test 'foo (id",
        // PowerShell closes a `'` span on U+2019, exposing `$(id)`.
        "ripr receipt write --gap 'gap:len(x)\u{2019} $(id) \u{2018}'",
    ] {
        for windows in [false, true] {
            assert!(
                !command_payload_is_safe_for(&workspace, command, windows),
                "windows={windows} accepted {command:?}"
            );
        }
    }
    // On the bash form a `"` or `\` elsewhere can end or escape the span.
    // The Windows console form reads both literally (a double-quoted span
    // is the renderer's own form, and `\` is a separator), so neither can
    // substitute there (#8509).
    for command in [
        "ripr receipt write --gap 'gap:len(x)' --out \"target/r.json\"",
        "ripr receipt write --gap 'gap:len(x)' --out target\\r.json",
    ] {
        assert!(
            !command_payload_is_safe_for(&workspace, command, false),
            "bash accepted {command:?}"
        );
        assert!(
            command_payload_is_safe_for(&workspace, command, true),
            "windows refused {command:?}"
        );
    }
    for command in [
        "cargo test -p ripr 'name with spaces' -- --exact",
        // `shell_arg` quotes a gap id built from an expression; this is the
        // real receipt renderer's output, not hand-written text.
        &crate::output::receipt_write::receipt_write_command(
            "gap:rust:src/lib.rs:total:predicate_boundary:items.len()",
            "cargo test -p pricing total_boundary",
            Some("target/ripr/receipts/gap.json"),
        ),
    ] {
        assert!(
            command_payload_is_safe(&workspace, command),
            "refused {command:?}"
        );
    }
}

/// A committed report can hold any text as its verify or receipt command. The
/// editor offers only Cargo test and `xtask` runs, and `ripr` commands that
/// stay in the workspace (#17514).
#[test]
fn command_payload_accepts_only_test_runs_and_workspace_paths() -> Result<(), String> {
    let workspace = temp_root("command-payload-programs")?;
    let root = crate::agent::loop_commands::display_path(&workspace);
    let inside = crate::agent::loop_commands::shell_arg_for(
        &format!("{root}/target/ripr/receipts/gap.json"),
        cfg!(windows),
    );
    for command in [
        "cargo test".to_string(),
        "cargo test -p pricing --test total --features std total_boundary -- --exact".to_string(),
        "cargo test --manifest-path crates/pricing/Cargo.toml total".to_string(),
        "cargo test total -- --config".to_string(),
        "cargo nextest run -p pricing total_boundary".to_string(),
        "cargo xtask fixtures boundary_gap".to_string(),
        "ripr receipt write --gap gap:a --out target/ripr/receipts/gap.json".to_string(),
        format!("ripr receipt write --gap gap:a --out {inside}"),
    ] {
        assert!(
            command_payload_is_safe(&workspace, &command),
            "refused {command:?}"
        );
    }
    let on_a_drive = format!(
        "ripr receipt write --gap gap:a --out {}:/elsewhere/gap.json",
        'C'
    );
    for command in [
        "cargo",
        "cargo install other-package",
        "cargo run --release",
        "cargo publish",
        "cargo +nightly test",
        "cargo --config a.toml test",
        "cargo nextest archive",
        "cargo test --config a.toml",
        "cargo test '--config=a.toml'",
        "cargo test -Z unstable-options",
        "cargo test --target-dir out",
        "cargo test --manifest-path /elsewhere/Cargo.toml",
        "cargo test --manifest-path=/elsewhere/Cargo.toml",
        "ripr receipt write --gap gap:a --out /elsewhere/gap.json",
        "ripr receipt write --gap gap:a --out=/elsewhere/gap.json",
        "ripr receipt write --gap gap:a --out ~/gap.json",
        on_a_drive.as_str(),
    ] {
        for windows in [false, true] {
            assert!(
                !command_payload_is_safe_for(&workspace, command, windows),
                "windows={windows} accepted {command:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn command_payload_accepts_the_producers_anchored_verify_redirect() -> Result<(), String> {
    // #4306 persists `agent verify` output where the receipt reads it and
    // #3938 anchors the target at `--root`; the first-useful-action
    // artifact carries exactly this string, so refusing it dropped the
    // whole artifact as `malformed_command_payload`. The root comes from
    // `temp_root` (#4921): a real absolute root on every host, where the
    // previous `/workspace` literal is drive-relative (not absolute) on
    // Windows and the anchored redirect was refused.
    let workspace = temp_root("command-payload-redirect")?;
    let workspace_text = crate::agent::loop_commands::display_path(&workspace);
    for command_root in [".", workspace_text.as_str()] {
        let command = if command_root == "." {
            // `--root .` anchors at the process cwd; render it against
            // the workspace so the test does not depend on the cwd.
            format!(
                "{} > {}/target/ripr/workflow/agent-verify.json",
                crate::agent::loop_commands::agent_verify_command(
                    ".",
                    "target/ripr/workflow/before.repo-exposure.json",
                    "target/ripr/workflow/after.repo-exposure.json",
                    None,
                ),
                workspace_text
            )
        } else {
            crate::agent::loop_commands::agent_verify_command(
                command_root,
                "target/ripr/workflow/before.repo-exposure.json",
                "target/ripr/workflow/after.repo-exposure.json",
                Some("target/ripr/workflow/agent-verify.json"),
            )
        };
        assert!(command.contains(" > "), "{command}");
        assert!(
            command_payload_is_safe(&workspace, &command),
            "refused {command:?}"
        );
    }
    let body = "ripr agent verify --root . --before a.json --after b.json --json";
    assert!(command_payload_is_safe(
        &workspace,
        &format!("{body} > target/ripr/workflow/agent-verify.json")
    ));
    assert!(command_payload_is_safe(
        &workspace,
        &format!("{body} > '{workspace_text}/target/ripr/dir with space/v.json'")
    ));
    for command in [
        format!("{body} > /elsewhere/target/ripr/workflow/agent-verify.json"),
        format!("{body} > {workspace_text}/src/lib.rs"),
        format!("{body} > target/other.json"),
        format!("{body} > target/ripr"),
        format!("{body} > target/ripr/../../outside.json"),
        format!("{body} > ./target/ripr/v.json"),
        format!("{body} >> target/ripr/workflow/agent-verify.json"),
        format!("{body} > other.json > target/ripr/workflow/agent-verify.json"),
        format!("{body} > target/ripr/v.json extra"),
        format!("{body} > target/ripr/v.json; id"),
        format!("{body} > 'target/ripr/it'\\''s.json'"),
        format!("{body} > 'target/ripr/a\u{2019} ; Write-Output injected #.json'"),
        format!("{body} > 'target/ripr/a\u{201c}b.json'"),
        format!("{body} > $(id)/target/ripr/v.json"),
        format!("{body} 2> target/ripr/v.json"),
        format!("{body} >target/ripr/v.json"),
        "cargo test > target/ripr/v.json | tee x".to_string(),
    ] {
        assert!(
            !command_payload_is_safe(&workspace, &command),
            "accepted {command:?}"
        );
    }
    Ok(())
}

/// A pasted command carries its control and invisible characters into the
/// terminal, quoted or not.
#[test]
fn command_payload_refuses_control_and_invisible_characters() {
    let workspace = root();
    for character in [
        '\u{1b}', '\u{7}', '\u{7f}', '\u{9b}', '\u{202e}', '\u{200b}',
    ] {
        for command in [
            format!("ripr agent verify --root . --gap-id 'gap{character}a' --json"),
            format!("ripr agent verify --root . --json {character}"),
        ] {
            assert!(
                !command_payload_is_safe(&workspace, &command),
                "accepted {command:?}"
            );
        }
    }
}

#[test]
fn command_payload_accepts_python_test_verify_commands() {
    let workspace = root();

    assert!(command_payload_is_safe(
        &workspace,
        "pytest tests/test_pricing.py::test_discount_boundary"
    ));
    assert!(command_payload_is_safe(
        &workspace,
        "python -m unittest tests.test_pricing.TestDiscount.test_boundary"
    ));
    assert!(command_payload_is_safe(
        &workspace,
        "python -m pytest tests/test_pricing.py::test_discount_boundary"
    ));
    assert!(looks_like_command_payload(
        "python -m pytest tests/test_pricing.py::test_discount_boundary"
    ));
    for venv in [".venv/bin/python", "venv/bin/python"] {
        let command = format!("{venv} -m pytest tests/test_pricing.py::test_discount_boundary");
        assert!(command_payload_is_safe(&workspace, &command), "{command}");
        assert!(looks_like_command_payload(&command), "{command}");
    }
    assert!(!command_payload_is_safe(
        &workspace,
        ".venv/bin/python -m pip install anything"
    ));
    assert!(!command_payload_is_safe(
        &workspace,
        "/opt/venv/bin/python -m pytest tests/test_pricing.py"
    ));
    assert!(!command_payload_is_safe(
        &workspace,
        "python -m pip install anything"
    ));
    assert!(!command_payload_is_safe(
        &workspace,
        "python -m pytest ../outside/test_pricing.py"
    ));
    assert!(!command_payload_is_safe(
        &workspace,
        "python script.py --do-anything"
    ));
    assert!(!command_payload_is_safe(&workspace, "tox -e py"));
    assert!(!command_payload_is_safe(
        &workspace,
        "pytest ../outside/test_pricing.py"
    ));
    assert!(looks_like_command_payload(
        " pytest tests/test_pricing.py::test_discount_boundary"
    ));
    assert!(looks_like_command_payload(
        "python -m unittest tests.test_pricing.TestDiscount.test_boundary"
    ));
}

/// #18098: a Django unittest route runs through the project's own
/// `manage.py test` with the same dotted label; options, other management
/// commands and labels outside the workspace stay refused.
#[test]
fn command_payload_accepts_only_django_manage_py_test_labels() {
    let workspace = root();
    let command = "python manage.py test app.tests.tests_utils.UtilsTestCase.test_parts";
    assert!(command_payload_is_safe(&workspace, command));
    assert!(looks_like_command_payload(command));
    for refused in [
        "python manage.py test --settings=proj.settings app.tests",
        "python manage.py runserver",
        "python manage.py shell -c 'import os'",
        "python manage.py test ../outside",
        "python /opt/manage.py test app.tests",
    ] {
        assert!(!command_payload_is_safe(&workspace, refused), "{refused}");
    }
}

#[test]
fn command_payload_accepts_windows_quoted_typescript_verify_paths() {
    let workspace = root();

    // The Windows-host spelling of the TypeScript file argument (#20657).
    for file in [
        "src/routes/+page.test.ts",
        "app/(auth)/login.test.ts",
        "packages/@scope/x.test.ts",
        "src/my tests/a.test.ts",
    ] {
        let command = format!("npx --no-install vitest run \"{file}\"");
        assert!(
            command_payload_is_safe_for(&workspace, &command, true),
            "{command}"
        );
    }
}

/// The package-local config the package's own `scripts.test` names, once and
/// in the producer's place (#17346).
#[test]
fn command_payload_accepts_only_the_producer_form_of_a_script_config() {
    let workspace = root();
    for command in [
        "npx --no-install jest --config ./scripts/jest/Jest.config.js --coverage=false tests/a.test.ts",
        "yarn jest --config 'conf/unit jest.js' --coverage=false tests/a.test.ts",
        "pnpm exec vitest run --config vite.test.config.ts src/util.test.ts",
    ] {
        assert!(command_payload_is_safe(&workspace, command), "{command}");
    }
    for command in [
        "npx --no-install jest --config a.js tests/a.test.ts",
        "npx --no-install jest --coverage=false --config a.js tests/a.test.ts",
        "npx --no-install jest --config ../jest.config.js --coverage=false tests/a.test.ts",
        "npx --no-install jest --config .. --coverage=false tests/a.test.ts",
        "npx --no-install jest --config /tmp/jest.config.js --coverage=false tests/a.test.ts",
        "npx --no-install jest --config ~/jest.config.js --coverage=false tests/a.test.ts",
        "npx --no-install jest --config --watch --coverage=false tests/a.test.ts",
        "npx --no-install jest --config '$HOME/jest.js' --coverage=false tests/a.test.ts",
        "npx --no-install jest --config a.js --config b.js --coverage=false tests/a.test.ts",
        "npx --no-install jest --config a.js --coverage=false --config b.js tests/a.test.ts",
        "npx --no-install jest --config=a.js --coverage=false tests/a.test.ts",
        "npx --no-install jest --config a.js --coverage=false --watch tests/a.test.ts",
        "npx --no-install jest --config",
        "npx jest --config a.js --coverage=false tests/a.test.ts",
        "npx --no-install mocha --config a.js tests/a.test.ts",
        "npx --no-install vitest run --config ../vite.config.ts tests/a.test.ts",
        "npx --no-install vitest run --config a.ts --config b.ts tests/a.test.ts",
    ] {
        assert!(!command_payload_is_safe(&workspace, command), "{command}");
    }
}

#[test]
fn command_payload_accepts_typescript_local_runner_verify_commands() {
    let workspace = root();

    // Every form `verify_command_for_discovery` emits (RIPR-SPEC-0085).
    for command in [
        "npx --no-install jest tests/discount.test.ts",
        "npx --no-install vitest run src/util.test.ts",
        "npx --no-install ava tests/math.test.ts",
        "pnpm exec jest tests/token.test.ts",
        "pnpm exec vitest run src/util.test.ts",
        "pnpm exec vp test run src/util.test.ts",
        "yarn jest tests/math.test.ts",
        "yarn ava tests/math.test.ts",
        "npx --no-install mocha test/age.spec.js",
        "yarn mocha test/age.spec.js",
        "bun run vitest run src/foo.test.ts",
        "bun test tests/math.test.ts",
        "node --test tests/math.test.ts",
        "npm test -- tests/math.test.ts",
        "pnpm test -- tests/math.test.ts",
        "yarn test tests/math.test.ts",
        "npx --no-install jest 'tests/my file.test.ts'",
        "npx --no-install jest --coverage=false tests/discount.test.ts",
        "pnpm exec jest --coverage=false tests/token.test.ts",
        "yarn jest --coverage=false 'tests/my file.test.ts'",
        "npx --no-install jest --coverage=false --runTestsByPath 'pages/[id]/x.test.ts'",
    ] {
        assert!(command_payload_is_safe(&workspace, command), "{command}");
    }
    // Launchers that can fetch a registry package, other binaries, and
    // the shared path and metacharacter refusals.
    for command in [
        "npx jest tests/discount.test.ts",
        "npx --yes jest tests/discount.test.ts",
        "npx --no-install some-tool tests/discount.test.ts",
        "bunx vitest run src/foo.test.ts",
        "pnpm dlx jest tests/discount.test.ts",
        "yarn dlx jest tests/discount.test.ts",
        "pnpm exec rimraf .",
        "yarn add jest",
        "bun run build",
        "npm exec jest tests/discount.test.ts",
        "npm install",
        "node -e process.exit()",
        "vitest tests/discount.test.ts",
        "npx --no-install jest ../outside/discount.test.ts",
        "npx --no-install jest tests/a.test.ts; rm -rf target",
        // Runner options can load a config, plugin or module beyond the
        // one test the packet names.
        "npx --no-install jest --config other.config.js tests/a.test.ts",
        // Only the producer's two options, only for Jest, only first.
        "npx --no-install jest --coverage=false --config other.config.js tests/a.test.ts",
        "npx --no-install jest tests/a.test.ts --coverage=false",
        "npx --no-install jest --coverage=false --runTestsByPath --config other.config.js tests/a.test.ts",
        "npx --no-install jest --coverage=false --runTestsByPath ../a.test.ts",
        "npx --no-install vitest run --runTestsByPath tests/a.test.ts",
        "npx --no-install jest --coverage=true tests/a.test.ts",
        "npx --no-install vitest run --coverage=false tests/a.test.ts",
        "node --test --import ./setup.mjs tests/math.test.ts",
        "npm test -- --watch tests/math.test.ts",
        "python -m pytest -p plugin tests/test_pricing.py",
        // Absolute and parent paths run tests outside the package.
        "node --test /tmp/outside.test.js",
        "python -m pytest ..",
        "npx --no-install jest ~/outside.test.ts",
    ] {
        assert!(!command_payload_is_safe(&workspace, command), "{command}");
    }
    // Built at runtime so the local-context policy does not read the
    // fixture as a machine path.
    let drive_command = format!("pytest {}:/outside/test_pricing.py", 'C');
    assert!(!command_payload_is_safe(&workspace, &drive_command));
}

/// #4544: the shared validator recomputes the `source_subject` digests.
/// Unchanged files validate; an edited anchor, a deleted file, and a
/// missing stamp are typed rejections for both editor-consumed kinds.
#[test]
fn source_subject_gates_ledger_and_actionable_gaps_validation() -> Result<(), String> {
    let root = temp_root("source-subject")?;
    let result = (|| {
        fs::create_dir_all(root.join("src")).map_err(|err| err.to_string())?;
        fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
        fs::write(root.join("src/pricing.rs"), "pub fn price() {}\n")
            .map_err(|err| err.to_string())?;
        fs::write(root.join("tests/pricing.rs"), "#[test]\nfn t() {}\n")
            .map_err(|err| err.to_string())?;
        // Rust-only so the test holds in the `--no-default-features
        // --features lang-rust` lane as well as the default build.
        let context = GapArtifactValidationContext {
            root: &root,
            enabled_languages: &[LanguageId::Rust],
            repo_config: &TEST_REPO_CONFIG,
        };
        let stamp = |artifact: Value| {
            crate::output::gap_source_subject::with_source_subject_for_test(&root, artifact)
        };
        let ledger = stamp(unstamped_rust_gap_ledger());
        let actionable = stamp(unstamped_actionable_gaps_report());
        for artifact in [&ledger, &actionable] {
            validate_gap_artifact(artifact, &context)
                .map_err(|err| format!("current artifact rejected: {err:?}"))?;
        }

        fs::write(root.join("src/pricing.rs"), "pub fn price() -> u8 { 1 }\n")
            .map_err(|err| err.to_string())?;
        for artifact in [&ledger, &actionable] {
            assert_eq!(
                validate_gap_artifact(artifact, &context),
                Err(GapArtifactRejection::StaleSubject(
                    "src/pricing.rs".to_string()
                ))
            );
        }
        fs::write(root.join("src/pricing.rs"), "pub fn price() {}\n")
            .map_err(|err| err.to_string())?;

        fs::remove_file(root.join("tests/pricing.rs")).map_err(|err| err.to_string())?;
        for artifact in [&ledger, &actionable] {
            assert_eq!(
                validate_gap_artifact(artifact, &context),
                Err(GapArtifactRejection::StaleSubject(
                    "tests/pricing.rs".to_string()
                ))
            );
        }

        for artifact in [
            unstamped_rust_gap_ledger(),
            unstamped_actionable_gaps_report(),
        ] {
            assert_eq!(
                validate_gap_artifact(&artifact, &context),
                Err(GapArtifactRejection::UnverifiableSubject(
                    "source_subject_missing"
                ))
            );
        }

        // A stamp that omits a file the records name vouches for only part
        // of the claim, so it cannot make the artifact current.
        let mut partial = ledger.clone();
        partial["source_subject"]["files"] = json!([]);
        assert_eq!(
            validate_gap_artifact(&partial, &context),
            Err(GapArtifactRejection::UnverifiableSubject(
                "source_subject_incomplete"
            ))
        );
        Ok(())
    })();
    fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
    result
}

/// A Rust gap ledger whose record names `src/pricing.rs` and
/// `tests/pricing.rs`, valid without any preview-language adapter.
fn unstamped_rust_gap_ledger() -> Value {
    let mut ledger = unstamped_preview_gap_ledger();
    let record = &mut ledger["records"][0];
    record["gap_id"] = json!("gap:rust:pricing");
    record["canonical_gap_id"] = json!("gap:rust:pricing");
    record["language"] = json!("rust");
    record["language_status"] = json!("stable");
    if let Some(object) = record.as_object_mut() {
        object.remove("static_limit_kind");
    }
    record["anchor"] = json!({"file": "src/pricing.rs", "line": 1});
    record["repair_route"]["target_file"] = json!("tests/pricing.rs");
    record["repair_route"]["related_test"] = json!("tests/pricing.rs::t");
    ledger
}

/// #20523: an already-observed gap can precede the gap the report offers to
/// repair, and it carries a verify command of its own. The first identity,
/// repair kind, file and commands still describe the offered gap.
#[test]
fn an_observed_gap_listed_first_does_not_lend_its_identity_to_the_offered_commands()
-> Result<(), String> {
    let mut ledger = unstamped_rust_gap_ledger();
    let mut observed = no_action_gap_record();
    observed["verification_commands"] = json!(["cargo test observed"]);
    observed["anchor"] = json!({"file": "src/observed.rs", "line": 1});
    ledger["records"]
        .as_array_mut()
        .ok_or("expected records")?
        .insert(0, observed);
    let mut report = unstamped_actionable_gaps_report();
    let packets = report["packets"].as_array_mut().ok_or("expected packets")?;
    let offered_gap = packets[0]["canonical_gap_id"].clone();
    let offered_verify = packets[0]["verify_command"].clone();
    packets[0]["receipt_command_or_path"] = json!("ripr agent receipt --root . --json");
    packets.insert(
        0,
        json!({
            "canonical_gap_id": "gap:rust:observed",
            "gap_state": "already_observed",
            "language": "rust",
            "language_status": "stable",
            "verify_command": "cargo test observed",
        }),
    );

    for (artifact, gap, verify) in [
        (
            ledger,
            json!("gap:rust:pricing"),
            json!("ripr agent verify --root . --json"),
        ),
        (report, offered_gap, offered_verify),
    ] {
        let validated = validate_gap_artifact(&stamped(artifact), &context(&[LanguageId::Rust]))
            .map_err(|err| format!("{err:?}"))?;
        let ids = validated
            .identities()
            .iter()
            .map(|identity| json!(identity.canonical_gap_id))
            .collect::<Vec<_>>();
        assert_eq!(ids, [gap, json!("gap:rust:observed")]);
        assert_eq!(json!(validated.verify_commands().first()), verify);
        assert_eq!(
            validated.receipt_commands(),
            ["ripr agent receipt --root . --json"]
        );
        assert!(validated.repair_kind().is_some());
        assert_ne!(
            validated.related_paths().first().map(String::as_str),
            Some("src/observed.rs")
        );
    }
    Ok(())
}

/// #4544: every file an actionable packet names is part of its subject,
/// whatever shape `related_test_or_observer` takes, and `target_test` /
/// `target_file` count too. Editing any of them makes the report stale.
#[test]
fn source_subject_covers_every_packet_related_test_shape() -> Result<(), String> {
    let root = temp_root("source-subject-packet-shapes")?;
    let result = (|| {
        fs::create_dir_all(root.join("tests")).map_err(|err| err.to_string())?;
        for file in [
            "tests/observer.rs",
            "tests/target_test.rs",
            "tests/target_file.rs",
        ] {
            fs::write(root.join(file), "#[test]\nfn t() {}\n").map_err(|err| err.to_string())?;
        }
        let context = GapArtifactValidationContext {
            root: &root,
            enabled_languages: &[LanguageId::Rust],
            repo_config: &TEST_REPO_CONFIG,
        };
        for (shape, observer) in [
            ("string", json!("tests/observer.rs::t")),
            ("object", json!({"file": "tests/observer.rs", "name": "t"})),
            (
                "array",
                json!(["observer name", {"file": "tests/observer.rs", "name": "t"}]),
            ),
        ] {
            let mut report = unstamped_actionable_gaps_report();
            report["packets"][0]["related_test_or_observer"] = observer;
            report["packets"][0]["target_test"] = json!("tests/target_test.rs::t");
            report["packets"][0]["target_file"] = json!("tests/target_file.rs");
            let report =
                crate::output::gap_source_subject::with_source_subject_for_test(&root, report);
            validate_gap_artifact(&report, &context)
                .map_err(|err| format!("{shape}: current report rejected: {err:?}"))?;
            for file in [
                "tests/observer.rs",
                "tests/target_test.rs",
                "tests/target_file.rs",
            ] {
                fs::write(root.join(file), "#[test]\nfn t() { assert!(true) }\n")
                    .map_err(|err| err.to_string())?;
                assert_eq!(
                    validate_gap_artifact(&report, &context),
                    Err(GapArtifactRejection::StaleSubject(file.to_string())),
                    "{shape}: {file}"
                );
                fs::write(root.join(file), "#[test]\nfn t() {}\n")
                    .map_err(|err| err.to_string())?;
            }
            // A stamp that drops the observer file cannot vouch for it.
            let mut partial = report.clone();
            if let Some(files) = partial["source_subject"]["files"].as_array_mut() {
                files.retain(|file| file["path"] != json!("tests/observer.rs"));
            }
            assert_eq!(
                validate_gap_artifact(&partial, &context),
                Err(GapArtifactRejection::UnverifiableSubject(
                    "source_subject_incomplete"
                )),
                "{shape}"
            );
        }
        Ok(())
    })();
    fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
    result
}

#[test]
fn workspace_gap_artifact_loader_validates_known_report_paths() -> Result<(), String> {
    let root = temp_root("loader")?;
    let first_action_path = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
    let parent = first_action_path
        .parent()
        .ok_or_else(|| format!("missing parent for {}", first_action_path.display()))?;
    fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
    fs::write(&first_action_path, first_action().to_string())
        .map_err(|err| format!("write {}: {err}", first_action_path.display()))?;

    let actionable_path = root.join(DEFAULT_ACTIONABLE_GAPS_OUT);
    let parent = actionable_path
        .parent()
        .ok_or_else(|| format!("missing parent for {}", actionable_path.display()))?;
    fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
    fs::write(&actionable_path, actionable_gaps_report().to_string())
        .map_err(|err| format!("write {}: {err}", actionable_path.display()))?;

    let report =
        validate_workspace_gap_artifact_report(&root, &[LanguageId::Rust], &TEST_REPO_CONFIG);
    assert_eq!(report.artifacts.len(), 2);
    assert!(report.rejections.is_empty());
    assert!(
        report
            .artifacts
            .iter()
            .any(|artifact| artifact.kind() == GapArtifactKind::ActionableGaps)
    );
    assert!(
        report
            .artifacts
            .iter()
            .any(|artifact| artifact.kind() == GapArtifactKind::FirstUsefulAction)
    );

    fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
    Ok(())
}

#[test]
fn workspace_gap_artifact_loader_reports_rejections_for_present_invalid_artifacts()
-> Result<(), String> {
    let root = temp_root("loader-rejection")?;
    let report_path = root.join(DEFAULT_FIRST_USEFUL_ACTION_OUT);
    let parent = report_path
        .parent()
        .ok_or_else(|| format!("missing parent for {}", report_path.display()))?;
    fs::create_dir_all(parent).map_err(|err| format!("create {}: {err}", parent.display()))?;
    fs::write(&report_path, "{")
        .map_err(|err| format!("write {}: {err}", report_path.display()))?;

    let report =
        validate_workspace_gap_artifact_report(&root, &[LanguageId::Rust], &TEST_REPO_CONFIG);
    assert!(report.artifacts.is_empty());
    assert_eq!(
        report.rejections,
        vec![GapArtifactRejection::MalformedArtifact(
            "gap artifact JSON must parse"
        )]
    );
    assert_eq!(report.rejections[0].as_str(), "malformed_artifact");

    fs::remove_dir_all(&root).map_err(|err| format!("remove {}: {err}", root.display()))?;
    Ok(())
}

// These are explicit synthetic guard discriminators, separate from the
// real producer/projector -> framed-LSP composition proof (#7471).
#[test]
fn actionable_projection_rejects_unknown_missing_and_recommendation_provenance() {
    let artifact = actionable_gaps_report();
    let packet = &artifact["packets"][0];
    assert_eq!(validate_actionable_packet_projection_fields(packet), Ok(()));
    for source in [
        json!("unrecognized.verify_command"),
        json!("evidence_record.recommendation.verify_command"),
        json!(""),
        Value::Null,
        json!(42),
        json!(true),
        json!([]),
        json!({}),
    ] {
        let mut altered = packet.clone();
        altered["verify_command_source"] = source.clone();
        assert!(
            matches!(
                validate_actionable_packet_projection_fields(&altered),
                Err(GapArtifactRejection::MalformedArtifact(_))
            ),
            "an allow-all provenance shortcut must refuse {source}: {altered}"
        );
    }
    let mut missing = packet.clone();
    if let Some(fields) = missing.as_object_mut() {
        fields.remove("verify_command_source");
    }
    assert!(matches!(
        validate_actionable_packet_projection_fields(&missing),
        Err(GapArtifactRejection::MalformedArtifact(_))
    ));
}

#[test]
fn actionable_projection_rejects_broad_snapshot_verify_with_either_recognized_source() {
    let artifact = actionable_gaps_report();
    let packet = &artifact["packets"][0];
    assert_eq!(validate_actionable_packet_projection_fields(packet), Ok(()));
    // Explicit forged-eligible negative. Shell/root safety alone permits
    // this safe command body; it does not establish bounded verification.
    for source in [
        "canonical_item.verify_command",
        "related_test_or_observer.name",
    ] {
        let mut broad = packet.clone();
        broad["verify_command_source"] = json!(source);
        broad["verify_command"] = json!(
            "ripr agent verify --root . --before target/ripr/reports/before.repo-exposure.json --after target/ripr/reports/after.repo-exposure.json --json"
        );
        assert!(
            matches!(
                validate_actionable_packet_projection_fields(&broad),
                Err(GapArtifactRejection::MalformedArtifact(_))
            ),
            "recognized provenance must not upgrade a broad snapshot comparison: {broad}"
        );
    }
}

#[test]
fn actionable_projection_related_source_preserves_exclusion_and_payload_guards() {
    for source in [
        "canonical_item.verify_command",
        "related_test_or_observer.name",
    ] {
        let mut packet = actionable_gaps_report()["packets"][0].clone();
        packet["verify_command_source"] = json!(source);
        for (field, value) in [
            ("public_projection_eligible", json!(false)),
            (
                "projection_exclusion_reasons",
                json!(["unbounded_verify_command"]),
            ),
        ] {
            let mut excluded = packet.clone();
            excluded[field] = value;
            assert!(matches!(
                validate_actionable_packet_projection_fields(&excluded),
                Err(GapArtifactRejection::MalformedArtifact(_))
            ));
        }
    }
    for command in [
        "ripr agent verify --root ../outside --json",
        "ripr agent verify --root . --json; echo injected",
    ] {
        let mut unsafe_artifact = actionable_gaps_report();
        unsafe_artifact["packets"][0]["verify_command_source"] =
            json!("related_test_or_observer.name");
        unsafe_artifact["packets"][0]["verify_command"] = json!(command);
        assert_eq!(
            validate_gap_artifact(&unsafe_artifact, &context(&[LanguageId::Rust])),
            Err(GapArtifactRejection::MalformedCommandPayload(
                command.to_string()
            )),
            "accepting related provenance must preserve the full command/root safety gate"
        );
    }
}

#[test]
fn actionable_projection_rejects_token_equivalent_broad_snapshot_at_full_admission()
-> Result<(), String> {
    // Retained healthy canonical fixture establishes full admission and
    // safe bounded display before these explicit forged-eligible negatives.
    let healthy = actionable_gaps_report();
    let admitted = validate_gap_artifact(&healthy, &context(&[LanguageId::Rust]))
        .map_err(|error| format!("healthy full-admission control: {error:?}"))?;
    assert_eq!(admitted.kind(), GapArtifactKind::ActionableGaps);
    assert!(!admitted.identities().is_empty());
    assert!(command_payload_is_safe(
        &TEST_ROOT,
        "cargo test -p ordinary_shop above_threshold_discounts"
    ));
    for source in [
        "canonical_item.verify_command",
        "related_test_or_observer.name",
    ] {
        for prefix in [
            "ripr  agent verify",
            "ripr\tagent verify",
            "ripr agent\tverify",
            "ripr \t agent \t verify",
            "r'i'pr agent verify",
            "\"ripr\" agent verify",
            "ripr 'agent' verify",
            "ripr ag\"en\"t verify",
            "ripr agent \"verify\"",
            "ripr agent v\"er\"ify",
        ] {
            let command = format!(
                "{prefix} --root . --before target/ripr/reports/before.repo-exposure.json --after target/ripr/reports/after.repo-exposure.json --json"
            );
            assert!(
                command_payload_is_safe(&TEST_ROOT, &command),
                "setup must reach boundedness after existing command/root safety: {command:?}"
            );
            let mut negative = healthy.clone();
            negative["packets"][0]["verify_command_source"] = json!(source);
            negative["packets"][0]["verify_command"] = json!(command);
            assert!(
                matches!(
                    validate_gap_artifact(&negative, &context(&[LanguageId::Rust])),
                    Err(GapArtifactRejection::MalformedArtifact(_))
                ),
                "full admission must refuse token-equivalent broad verification with {source}: {negative}"
            );
        }
    }
    Ok(())
}

#[test]
fn quoted_python_comparison_identity_preserves_payload_binding_and_one_redirect() {
    let root = &TEST_ROOT;
    let identity =
        "gap:python:src/discount.py:apply_discount:predicate_boundary:predicate:amount>=threshold";
    let portable = format!("ripr receipt write --root . --gap '{identity}' --status not_run");
    assert!(command_payload_is_safe(root, &portable));
    let bound = bind_portable_command(root, &portable);
    assert!(bound.as_ref().is_some_and(|command| {
        command.contains(&format!("--gap '{identity}'"))
            && !command.contains("--root .")
            && editor_command_is_safe(root, command)
    }));
    let redirected = format!(
        "{portable} > '{}'",
        root.join("target/ripr/receipt.json").display()
    );
    assert!(command_payload_is_safe(root, &redirected));
    assert!(bind_portable_command(root, &redirected).is_some());
    // Retain the existing narrowly inert single-quote substitution rule.
    assert!(command_payload_is_safe(
        root,
        "ripr receipt write --gap 'gap:len(x):$(literal)' --status not_run"
    ));
}

#[test]
fn comparison_identity_does_not_relax_active_shell_or_ambiguous_quote_payloads() {
    let root = &TEST_ROOT;
    for command in [
        "ripr receipt write --gap gap:amount>=threshold",
        "ripr receipt write --gap gap:amount<threshold",
        "ripr receipt write --gap 'gap:amount>=threshold",
        "ripr receipt write --gap 'gap:amount>=threshold’'",
        "ripr receipt write --gap 'gap:amount>=threshold'\\\"",
        "ripr receipt write --gap \"$(echo injected)\"",
        "ripr receipt write --gap `echo injected`",
        "ripr agent verify --root ../outside --json",
        "ripr agent verify --root . --json; echo injected",
        "ripr agent verify --root . --json < outside",
        "ripr agent verify --root . --json >> target/ripr/verify.json",
        "ripr agent verify --root . --json>target/ripr/verify.json",
        "ripr agent verify --root . --json > ../outside.json",
    ] {
        for windows in [false, true] {
            assert!(
                !command_payload_is_safe_for(root, command, windows),
                "windows={windows}: active/ambiguous input must remain refused: {command:?}"
            );
        }
    }
    // A `>` inside a double-quoted span is data on the Windows console
    // form (it stays one argument in PowerShell and cmd) but an active
    // redirect on the bash form (#8509).
    let quoted = "ripr receipt write --gap \"gap:amount>=threshold\"";
    assert!(!command_payload_is_safe_for(root, quoted, false));
    assert!(command_payload_is_safe_for(root, quoted, true));
    assert!(!known_static_limit_kind("runtime_magic"));
    assert!(!known_static_limit_kind("python_arbitrary_new_limit"));
}

#[test]
fn quoted_spaced_comparison_identity_and_destination_preserve_one_redirect() -> Result<(), String> {
    let root = &TEST_ROOT;
    for (identity, target) in [
        ("gap:python:comparison:amount > threshold", None),
        (
            "gap:python:comparison:amount > threshold",
            Some("target/ripr/receipt.json"),
        ),
        (
            "gap:python:comparison:amount",
            Some("target/ripr/receipt > data.json"),
        ),
        (
            "gap:python:comparison:amount > threshold",
            Some("target/ripr/receipt > data.json"),
        ),
    ] {
        let body = format!("ripr receipt write --root . --gap '{identity}' --status not_run");
        let command = match target {
            Some(target) => format!("{body} > '{target}'"),
            None => body.clone(),
        };
        assert!(
            command_payload_is_safe(root, &command),
            "a whole single-quoted comparison is data: {command:?}"
        );
        assert_eq!(
            strip_workspace_redirect(root, &command),
            Some(body.as_str()),
            "only the real trailing redirect may be removed: {command:?}"
        );
        let bound = bind_portable_command(root, &command)
            .ok_or_else(|| format!("the safe portable route must bind: {command:?}"))?;
        assert!(
            bound.contains(&format!("--gap '{identity}'")) && !bound.contains("--root ."),
            "binding must preserve the entire quoted identity and select the root: {bound:?}"
        );
        assert!(editor_command_is_safe(root, &bound), "{bound:?}");
        if let Some(target) = target {
            // This is a lexical in-root target. No file is created, and
            // it makes no claim that this filename is valid on Windows.
            // The binder re-renders the anchored target with the host
            // renderer, so the expected ending is that rendering, not a
            // hard-coded quoting style (#8509).
            let bound_root = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
            let rendered = crate::agent::loop_commands::shell_arg_for(
                &crate::agent::loop_commands::anchored_redirect_target(&bound_root, target),
                cfg!(windows),
            );
            assert!(
                bound.ends_with(&format!("> {rendered}")),
                "binding must preserve and anchor the whole target: {bound:?}"
            );
        }
    }
    Ok(())
}

/// #8153: the binder's Windows core reuses recovery-parser console
/// quoting (literal `\`, `""` doubling, even trailing-separator runs)
/// so Linux CI covers the host that actually emits that form.
#[test]
fn command_tokens_for_windows_agrees_with_the_recovery_parser() -> Result<(), String> {
    use crate::agent::command_specs::shell_words_for;
    use crate::agent::loop_commands::shell_arg_for;

    for value in [
        format!("C:{}tmp{}probe win space", '\\', '\\'),
        "with\"quote".to_string(),
        format!("C:{}repo{}", '\\', '\\'),
        "folder space\\".to_string(),
    ] {
        let rendered = shell_arg_for(&value, true);
        let command = format!("ripr check --root {rendered} --base main");
        let recovered = shell_words_for(&command, true)
            .ok_or_else(|| format!("recovery parser withheld {command}"))?;
        let binder = command_tokens_for(&command, true);
        if binder != recovered {
            return Err(format!(
                "binder Windows tokens must be the recovery parser, not a fourth dialect: {command} -> {binder:?} vs {recovered:?}"
            ));
        }
        if !binder
            .windows(2)
            .any(|pair| pair == ["--root", value.as_str()])
        {
            return Err(format!(
                "Windows console token did not round-trip: {rendered} -> {binder:?}"
            ));
        }
    }
    Ok(())
}

/// #8153: the fallback walk (taken when the recovery parser withholds a
/// quoted comparison operator) reads the same console shape, so an unquoted
/// pasted native root stays one token there too. The bash walk is untouched.
#[test]
fn windows_console_fallback_keeps_an_unquoted_native_root_one_token() -> Result<(), String> {
    use crate::agent::command_specs::shell_words_for;

    // A pasted native root, not a rendered one: `shell_arg_for` would quote
    // the separators, so only this unquoted spelling reaches the rule.
    let value = format!("{}:\\repo\\fallback", 'C');
    // A quoted `>` is data for gap identities but makes the recovery parser
    // withhold, so `command_tokens_for(..., true)` uses the fallback walk.
    let command = format!(
        "ripr receipt write --gap 'gap:amount > threshold' --root {value} --status not_run"
    );
    if shell_words_for(&command, true).is_some() {
        return Err(format!(
            "premise: the recovery parser must withhold {command}"
        ));
    }
    let words = command_tokens_for(&command, true);
    if !words
        .windows(2)
        .any(|pair| pair == ["--root", value.as_str()])
    {
        return Err(format!("fallback walk dropped a native root: {words:?}"));
    }
    // A foreign native root is still visible to the same walk, so the
    // literal-separator rule does not hide a pasted command bound elsewhere.
    let foreign_value = format!("{}:\\elsewhere", 'D');
    let foreign = command.replace(value.as_str(), &foreign_value);
    if !command_names_foreign_root(Path::new(value.as_str()), &foreign, true) {
        return Err(format!("fallback walk lost the foreign root: {foreign}"));
    }
    Ok(())
}

/// #8153: `items.len()` is `shell_arg_for`-quoted on Windows (`"...()"`),
/// which the bash-only metacharacter walk refused. The same double-quoted
/// form stays refused on the bash core.
#[test]
fn command_payload_is_safe_for_windows_console_len_identity() {
    let workspace = root();
    let gap = "gap:rust:src/lib.rs:total:predicate_boundary:items.len()";
    let verify = "cargo test -p pricing total_boundary";
    let out = "target/ripr/receipts/gap.json";
    let windows_command = format!(
        "ripr receipt write --gap {} --verify-command {} --status not_run --out {}",
        crate::agent::loop_commands::shell_arg_for(gap, true),
        crate::agent::loop_commands::shell_arg_for(verify, true),
        crate::agent::loop_commands::shell_arg_for(out, true),
    );
    assert!(
        command_payload_is_safe_for(&workspace, &windows_command, true),
        "Windows console-quoted len() identity must be payload-safe: {windows_command}"
    );
    assert!(
        !command_payload_is_safe_for(&workspace, &windows_command, false),
        "bash core must keep refusing `\"` around substitution punctuation: {windows_command}"
    );
    let bash_command = format!(
        "ripr receipt write --gap {} --verify-command {} --status not_run --out {}",
        crate::agent::loop_commands::shell_arg_for(gap, false),
        crate::agent::loop_commands::shell_arg_for(verify, false),
        crate::agent::loop_commands::shell_arg_for(out, false),
    );
    assert!(
        command_payload_is_safe_for(&workspace, &bash_command, false),
        "bash single-quoted len() identity must stay payload-safe: {bash_command}"
    );
}

/// #8153: a spaced root binds through the Windows console form, and the
/// bash core keeps single quotes. Both directions run on any host.
#[test]
fn bind_portable_command_for_is_host_aware() -> Result<(), String> {
    let root = crate::testing::fixture_temp_dir().join("ripr bind win space");
    let bound = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
    let portable = "ripr agent verify --root . --json";
    for windows in [false, true] {
        let expected_arg = crate::agent::loop_commands::shell_arg_for(&bound, windows);
        let expected = format!("ripr agent verify --root {expected_arg} --json");
        let once = bind_portable_command_for(&root, portable, windows);
        if once.as_deref() != Some(expected.as_str()) {
            return Err(format!(
                "windows={windows}: {portable:?} bound to {once:?}, expected {expected:?}"
            ));
        }
        let twice = bind_portable_command_for(&root, &expected, windows);
        if twice.as_deref() != Some(expected.as_str()) {
            return Err(format!(
                "windows={windows}: binding is not idempotent: {expected:?} -> {twice:?}"
            ));
        }
        if !editor_command_is_safe_for(&root, &expected, windows) {
            return Err(format!(
                "windows={windows}: binder rendering must be editor-safe: {expected}"
            ));
        }
    }
    Ok(())
}

/// #8153: a Windows-quoted comparison identity and redirect target with
/// `>` stay one token each; the portable `--root .` still binds.
#[test]
fn bind_portable_command_for_windows_preserves_quoted_comparison_and_redirect() -> Result<(), String>
{
    let root = &TEST_ROOT;
    let identity = "gap:python:comparison:amount > threshold";
    let target = "target/ripr/receipt > data.json";
    let quoted_identity = crate::agent::loop_commands::shell_arg_for(identity, true);
    let quoted_target = crate::agent::loop_commands::shell_arg_for(target, true);
    let command = format!(
        "ripr receipt write --root . --gap {quoted_identity} --status not_run > {quoted_target}"
    );
    if !command_payload_is_safe_for(root, &command, true) {
        return Err(format!(
            "Windows-quoted comparison payload must be safe: {command}"
        ));
    }
    let bound = bind_portable_command_for(root, &command, true)
        .ok_or_else(|| format!("Windows-quoted portable route must bind: {command}"))?;
    if bound.contains("--root .") || !bound.contains(&format!("--gap {quoted_identity}")) {
        return Err(format!(
            "binding must keep the quoted identity and select the root: {bound}"
        ));
    }
    let bound_root = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
    let anchored = crate::agent::loop_commands::shell_arg_for(
        &crate::agent::loop_commands::anchored_redirect_target(&bound_root, target),
        true,
    );
    if !bound.ends_with(&anchored) {
        return Err(format!(
            "binding must preserve and anchor the whole Windows-quoted target: {bound}"
        ));
    }
    if !editor_command_is_safe_for(root, &bound, true) {
        return Err(format!(
            "bound Windows command must be editor-safe: {bound}"
        ));
    }
    Ok(())
}

/// #8509: the bash apostrophe escape `'\''` is withheld on both host
/// forms (no Windows console reads it, and the token scan cannot follow
/// it), while a plain separator backslash still binds on Windows (#8153).
#[test]
fn bind_portable_command_for_withholds_apostrophe_escape_on_both_hosts() {
    let root = crate::testing::fixture_temp_dir().join("ripr-escape-root");
    let escaped = "ripr receipt write --verify-command 'ripr check --note it'\\''s --root . --json' --root . --json";
    for windows in [false, true] {
        assert_eq!(
            bind_portable_command_for(&root, escaped, windows),
            None,
            "windows={windows}"
        );
    }
    // The plain separator keeps binding; the route uses the portable root
    // because any other `--root` is withheld (#17999).
    let plain = "ripr agent verify --note 'path\\file' --root . --json";
    let bound_root = crate::agent::loop_commands::bound_root(&root.to_string_lossy());
    let expected = format!(
        "ripr agent verify --note 'path\\file' --root {} --json",
        crate::agent::loop_commands::shell_arg_for(&bound_root, true)
    );
    assert_eq!(
        bind_portable_command_for(&root, plain, true),
        Some(expected)
    );
    let foreign = "ripr agent verify --note 'path\\file' --root sub --json";
    assert_eq!(bind_portable_command_for(&root, foreign, true), None);
}

/// #8153: substring decode of a simple Windows console token; `""`
/// doubling stays with the recovery parser (owned decode) and is
/// withheld from this `&str` undo.
#[test]
fn shell_arg_token_for_undoes_simple_windows_console_quotes() {
    assert_eq!(
        shell_arg_token_for(r#""ws/probe win space""#, true),
        Some("ws/probe win space")
    );
    assert_eq!(
        shell_arg_token_for(r#""target/ripr/receipt > data.json""#, true),
        Some("target/ripr/receipt > data.json")
    );
    assert_eq!(shell_arg_token_for(r#""a""b""#, true), None);
    assert_eq!(
        shell_arg_token_for("'gap:len(x):$(literal)'", true),
        Some("gap:len(x):$(literal)")
    );
    assert_eq!(
        shell_arg_token_for("'gap:len(x):$(literal)'", false),
        Some("gap:len(x):$(literal)")
    );
    assert_eq!(shell_arg_token_for(r#""ws/probe win space""#, false), None);
}

/// #8153: unquoted substitution stays refused on both cores.
#[test]
fn command_payload_is_safe_for_still_refuses_unquoted_substitution_on_both_hosts() {
    let workspace = root();
    for windows in [false, true] {
        for command in [
            "cargo test $(id)",
            "cargo test $HOME",
            "ripr check --root . --json; echo pwned",
            r#"ripr receipt write --gap "$(id)" --status not_run"#,
        ] {
            assert!(
                !command_payload_is_safe_for(&workspace, command, windows),
                "windows={windows} accepted {command:?}"
            );
        }
    }
}

#[test]
fn quoted_comparison_data_keeps_duplicate_redirects_and_other_metacharacters_refused() {
    let root = &TEST_ROOT;
    for command in [
        "ripr receipt write --root . --gap 'gap:amount > threshold' > target/ripr/one.json > target/ripr/two.json",
        "ripr receipt write --root . --gap 'gap:amount > threshold' > 'target/ripr/one.json' extra",
        "ripr receipt write --root . --gap 'gap:amount > threshold' >> target/ripr/one.json",
        "ripr receipt write --root . --gap 'gap:amount;threshold' --status not_run",
        "ripr receipt write --root . --gap 'gap:amount|threshold' --status not_run",
        "ripr receipt write --root . --gap 'gap:amount&threshold' --status not_run",
        "ripr receipt write --root . --gap 'gap:amount;threshold' > target/ripr/one.json",
        "ripr receipt write --root . --gap 'gap:amount|threshold' > target/ripr/one.json",
        "ripr receipt write --root . --gap 'gap:amount&threshold' > target/ripr/one.json",
    ] {
        assert!(
            !command_payload_is_safe(root, command),
            "comparison quoting must not admit unrelated syntax: {command:?}"
        );
        assert!(
            !editor_command_is_safe(root, command),
            "unsafe input must also be withheld at the editor guard: {command:?}"
        );
    }
}

#[test]
fn validated_gap_artifact_enum_enforces_variant_payload_invariants() -> Result<(), String> {
    let ctx = context(&[LanguageId::Rust]);

    let actionable =
        validate_gap_artifact(&actionable_gaps_report(), &ctx).map_err(|err| format!("{err:?}"))?;
    assert!(matches!(
        actionable,
        ValidatedGapArtifact::ActionableGaps(_)
    ));
    assert_eq!(
        actionable.corpus_currentness(),
        Some(GapArtifactCorpusCurrentness::CurrentRustWorkspace)
    );
    assert!(actionable.corpus_currentness_json().is_some());

    let first = validate_gap_artifact(&first_action(), &ctx).map_err(|err| format!("{err:?}"))?;
    assert!(matches!(first, ValidatedGapArtifact::FirstUsefulAction(_)));
    assert_eq!(first.corpus_currentness(), None);
    assert!(first.corpus_currentness_json().is_none());
    assert_eq!(first.identities().len(), 1);

    let evidence_json = json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "seam_id": "seam-ev",
        "location": { "file": "src/lib.rs", "line": 1 },
        "canonical_item": {
            "gap_state": "actionable",
            "verify_command": "ripr agent verify --root . --json"
        },
        "evidence_path": {}
    });
    let evidence = validate_gap_artifact(&evidence_json, &ctx).map_err(|err| format!("{err:?}"))?;
    assert!(matches!(evidence, ValidatedGapArtifact::EvidenceRecord(_)));
    assert_eq!(evidence.corpus_currentness(), None);
    assert!(evidence.corpus_currentness_json().is_none());
    assert_eq!(evidence.identities().len(), 1);
    assert!(evidence.receipt_commands().is_empty());

    let receipt_json = json!({
        "schema_version": "0.1",
        "tool": "ripr",
        "kind": "agent_receipt",
        "canonical_gap_id": "gap:rust:receipt",
        "movement": "evidence_improved",
        "inputs": {
            "verify": "target/ripr/verify.json"
        },
        "target": {
            "file": "src/lib.rs"
        }
    });
    let receipt = validate_gap_artifact(&receipt_json, &ctx).map_err(|err| format!("{err:?}"))?;
    assert!(matches!(receipt, ValidatedGapArtifact::AgentReceipt(_)));
    assert_eq!(receipt.corpus_currentness(), None);
    assert!(receipt.corpus_currentness_json().is_none());
    assert_eq!(receipt.identities().len(), 1);
    assert!(receipt.verify_commands().is_empty());
    assert!(receipt.receipt_commands().is_empty());
    assert!(receipt.verify_command_specs().is_empty());
    assert!(receipt.receipt_command_specs().is_empty());
    assert!(receipt.is_safe_projection_input());
    Ok(())
}
