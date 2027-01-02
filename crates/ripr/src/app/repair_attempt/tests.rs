#![cfg(not(ripr_lib_test_skip = "app"))]
use super::*;

#[test]
fn explicit_store_traversal_refusal_names_the_flag() -> Result<(), String> {
    let id = RepairAttemptId::parse("repair-attempt-aaaaaaaaaaaaaaaaaaaaaaaa".to_string())?;
    let refused = explicit_store_locator(Path::new("."), Some(Path::new("../x")), Some(&id));
    let Err(message) = refused else {
        return Err("a traversing --store must be refused".to_string());
    };
    assert!(message.contains("--store ../x is refused"), "{message}");
    assert!(message.contains("pass --store naming"), "{message}");
    Ok(())
}

#[test]
fn repair_attempt_id_rejects_command_and_snapshot_wires() {
    for foreign in ["ripr:agent:verify", "snapshot:3", "gap:0102030405060708"] {
        assert!(
            RepairAttemptId::parse(foreign.to_string()).is_err(),
            "{foreign:?} must not parse as RepairAttemptId"
        );
    }
    let valid = "repair-attempt-0123456789abcdef01234567";
    let parsed = RepairAttemptId::parse(valid.to_string()).ok();
    assert_eq!(parsed.as_ref().map(RepairAttemptId::as_str), Some(valid));
    for suffix in [" ", "\n"] {
        let padded = format!("{valid}{suffix}");
        let label = padded.clone();
        assert!(
            RepairAttemptId::parse(padded).is_err(),
            "{label:?} must not parse as RepairAttemptId"
        );
    }
}

#[test]
fn receipt_id_shares_attempt_bound_wire_without_parsing_command_routes() -> Result<(), String> {
    let attempt = "repair-attempt-0123456789abcdef01234567";
    RepairAttemptId::parse(attempt.to_string())?;
    crate::domain::ReceiptId::parse(attempt).map_err(|error| error.to_string())?;
    assert_eq!(crate::domain::CommandId::parse(attempt).ok(), None);
    assert_eq!(
        crate::domain::ReceiptId::parse("ripr:agent:verify").ok(),
        None
    );
    Ok(())
}

use crate::testing::fixture_git::fixture_git_ok as run_git;
use crate::testing::verify_fixture::{mint_bound_receipt, mint_bound_receipt_pair};

fn test_root(label: &str) -> Result<PathBuf, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|error| format!("test clock failed: {error}"))?
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "ripr-repair-attempt-{label}-{}-{stamp}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {} failed: {error}", root.display()))?;
    root.canonicalize()
        .map_err(|error| format!("canonicalize {} failed: {error}", root.display()))
}

fn sample_manifest(root: &Path) -> Result<RepairAttemptManifest, String> {
    let attempt_id = repair_attempt_id_from_parts(
        &display_path(root),
        "seam:sample",
        "0123456789abcdef0123456789abcdef01234567",
        1,
        2,
        3,
    )?;
    let next_command = format!(
        "ripr agent repair --root . --attempt {} --phase after",
        attempt_id.as_str()
    );
    Ok(RepairAttemptManifest {
        schema_version: REPAIR_ATTEMPT_SCHEMA_VERSION.to_string(),
        kind: "repair_attempt".to_string(),
        repair_attempt_id: attempt_id,
        state: RepairAttemptState::AwaitingEdit,
        root: display_path(root),
        repository_head: "0123456789abcdef0123456789abcdef01234567".to_string(),
        producer_version: env!("CARGO_PKG_VERSION").to_string(),
        seam_id: "seam:sample".to_string(),
        gap_binding: None,
        created_unix_ms: 1,
        artifacts: vec![RepairAttemptArtifact {
            role: "before_snapshot".to_string(),
            path: "target/ripr/repair-attempts/sample/artifacts/before.json".to_string(),
            sha256: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
                .to_string(),
            bytes: 2,
        }],
        next_command,
        limitations: Vec::new(),
        non_claims: vec!["not merge authority".to_string()],
        after: None,
        focused_receipt_evaluation: None,
        last_after_refusal: None,
        after_refusal_count: 0,
        after_refusal_history: Vec::new(),
        terminal_artifacts: Vec::new(),
        store: None,
    })
}

fn prepared_store(root: &Path) -> Result<RepairAttemptStoreRef, String> {
    resolve_store(root, None, RepairAttemptStoreAccess::Prepare)
}

/// #8726: a manifest written before the count existed carries one refusal
/// only in `last_after_refusal`. The count and history seed from it before
/// the first append, so the budget does not undercount by one.
#[test]
fn legacy_manifest_refusal_seeds_count_and_history_before_the_first_append() -> Result<(), String> {
    let root = test_root("legacy-refusal-seed")?;
    let manifest = sample_manifest(&root)?;
    let mut json = serde_json::to_value(&manifest).map_err(|error| error.to_string())?;
    let object = json.as_object_mut().ok_or("manifest is not an object")?;
    object.insert(
        "last_after_refusal".to_string(),
        serde_json::json!({"reason": "legacy refusal", "repository_head": null, "recorded_unix_ms": 7}),
    );
    for field in ["after_refusal_count", "after_refusal_history"] {
        if object.remove(field).is_some() {
            return Err(format!("a fresh manifest should omit `{field}`"));
        }
    }
    let mut legacy: RepairAttemptManifest =
        serde_json::from_value(json).map_err(|error| error.to_string())?;
    if after_refusal_total(&legacy) != 1 || after_refusal_budget_exhausted(&legacy) {
        return Err("a legacy manifest holds exactly one known refusal".to_string());
    }
    push_after_refusal(
        &mut legacy,
        RepairAttemptAfterRefusal {
            reason: "second".to_string(),
            repository_head: None,
            recorded_unix_ms: 8,
        },
    );
    let reasons = legacy
        .after_refusal_history
        .iter()
        .map(|refusal| refusal.reason.as_str())
        .collect::<Vec<_>>();
    if legacy.after_refusal_count != 2 || reasons != ["legacy refusal", "second"] {
        return Err(format!(
            "legacy refusal was not seeded: {} {reasons:?}",
            legacy.after_refusal_count
        ));
    }
    validate_manifest(&legacy)?;
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

#[test]
fn repair_attempt_id_has_a_closed_shape() -> Result<(), String> {
    let id = repair_attempt_id_from_parts(
        "/repo",
        "seam:sample",
        "0123456789abcdef0123456789abcdef01234567",
        1,
        2,
        3,
    )?;
    if id.as_str().len() != REPAIR_ATTEMPT_ID_PREFIX.len() + REPAIR_ATTEMPT_ID_HEX_LEN {
        return Err(format!("unexpected repair attempt ID: {}", id.as_str()));
    }
    if RepairAttemptId::parse("attempt-not-valid").is_ok() {
        return Err("invalid repair attempt ID was accepted".to_string());
    }
    Ok(())
}

#[test]
fn packet_policy_selects_exact_seam_and_rejects_wrong_selection() -> Result<(), String> {
    let packet = serde_json::json!({
        "packets": [
            {"seam_id": "other", "allowed_edit_surface": ["tests/other.rs"], "forbidden_files": []},
            {"seam_id": "seam:sample", "allowed_edit_surface": ["tests/target.rs"], "forbidden_files": []}
        ]
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let selected = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    let selected = serde_json::to_value(selected).map_err(|error| error.to_string())?;
    if !selected.to_string().contains("tests/target.rs") {
        return Err("packet policy selected the wrong seam".to_string());
    }
    if edit_cage_policy_from_packet(&rendered, "missing-seam").is_ok() {
        return Err("packet policy accepted a missing seam".to_string());
    }
    Ok(())
}

const TS_GAP: &str = "gap:typescript:typescript_preview:1a2b3c4d";

fn typescript_gap_packet(edit_target: &str) -> Result<String, String> {
    serde_json::to_string(&serde_json::json!({
        "packets": [{
            "seam_id": TS_GAP,
            "allowed_edit_surface": [edit_target],
            "forbidden_files": ["src/pricing.ts"],
            "recommended_test": {"file": edit_target, "name": "test/pricing.test.ts::discounts"}
        }]
    }))
    .map_err(|error| error.to_string())
}

/// #9103: a gap-bound TypeScript packet names the canonical gap as its
/// seam id; the cage binds to exactly that packet and its test file.
#[test]
fn cage_policy_binds_a_typescript_gap_packet_to_its_test_file() -> Result<(), String> {
    // The `.spec.ts` file-name convention is a test surface only when
    // the TypeScript adapter is compiled in.
    let mut targets = vec!["test/pricing.test.ts"];
    #[cfg(feature = "lang-typescript")]
    targets.push("src/pricing.spec.ts");
    for target in targets {
        let policy = edit_cage_policy_from_packet(&typescript_gap_packet(target)?, TS_GAP)?;
        if policy.selected_target.path() != target || policy.inline_test_module_target {
            return Err(format!("cage did not bind {target}: {policy:?}"));
        }
    }
    // A different gap id selects no packet.
    if edit_cage_policy_from_packet(
        &typescript_gap_packet("test/pricing.test.ts")?,
        "gap:typescript:typescript_preview:ffffffff",
    )
    .is_ok()
    {
        return Err("a foreign gap id selected the packet".to_string());
    }
    Ok(())
}

#[test]
fn cage_policy_refuses_typescript_gap_packets_aimed_at_production_or_non_test_files()
-> Result<(), String> {
    for target in ["src/pricing.ts", "docs/pricing.md", "package.json"] {
        let error = match edit_cage_policy_from_packet(&typescript_gap_packet(target)?, TS_GAP) {
            Err(error) => error,
            Ok(_) => return Err(format!("{target} constructed a cage policy")),
        };
        if !error.contains("is not a test surface") {
            return Err(format!("{target}: unexpected refusal: {error}"));
        }
    }
    Ok(())
}

/// #9103: the gap marker is additive. A seam-bound manifest keeps its
/// exact bytes (no `gap_binding` key); a gap-bound one round-trips it.
#[test]
fn gap_binding_is_additive_and_round_trips_in_the_manifest() -> Result<(), String> {
    let root = test_repo_root("gap-binding-round-trip")?;
    let seam_bound = sample_manifest(&root)?;
    let seam_json = serde_json::to_string_pretty(&seam_bound).map_err(|error| error.to_string())?;
    if seam_json.contains("gap_binding") {
        return Err(format!(
            "a seam-bound manifest grew a gap marker:\n{seam_json}"
        ));
    }
    let reread: RepairAttemptManifest =
        serde_json::from_str(&seam_json).map_err(|error| error.to_string())?;
    if reread != seam_bound {
        return Err("seam-bound manifest did not round-trip".to_string());
    }

    let mut gap_bound = seam_bound.clone();
    gap_bound.seam_id = TS_GAP.to_string();
    gap_bound.gap_binding = Some(RepairAttemptGapBinding {
        base: "HEAD~1".to_string(),
        base_commit: Some("a".repeat(40)),
    });
    let gap_json = serde_json::to_string_pretty(&gap_bound).map_err(|error| error.to_string())?;
    if !gap_json.contains("\"gap_binding\": {\n    \"base\": \"HEAD~1\",\n    \"base_commit\": \"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"\n  }") {
        return Err(format!("gap marker not serialized:\n{gap_json}"));
    }
    let reread: RepairAttemptManifest =
        serde_json::from_str(&gap_json).map_err(|error| error.to_string())?;
    if reread != gap_bound {
        return Err("gap-bound manifest did not round-trip".to_string());
    }
    // The marker is part of the immutable before commitment.
    if manifest_before_bytes(&seam_bound)? == manifest_before_bytes(&gap_bound)? {
        return Err("the before commitment ignores the gap marker".to_string());
    }
    // Unknown marker fields stay refused.
    let forged = gap_json.replace("\"base\"", "\"base\": \"HEAD~1\", \"extra\"");
    if serde_json::from_str::<RepairAttemptManifest>(&forged).is_ok() {
        return Err("an unknown gap marker field was accepted".to_string());
    }
    Ok(())
}

/// #9103 review: a gap marker needs a non-empty base and, when present, a
/// full lowercase `base_commit`; an absent one stays valid (legacy C2a).
#[test]
fn gap_binding_validation_refuses_malformed_base_and_commit() -> Result<(), String> {
    let root = test_repo_root("gap-binding-validation")?;
    let mut manifest = sample_manifest(&root)?;
    manifest.seam_id = TS_GAP.to_string();
    let check = |manifest: &mut RepairAttemptManifest, base: &str, commit: Option<&str>| {
        manifest.gap_binding = Some(RepairAttemptGapBinding {
            base: base.to_string(),
            base_commit: commit.map(str::to_string),
        });
        validate_manifest(manifest).is_ok()
    };
    if !check(&mut manifest, "HEAD~1", Some(&"a".repeat(40))) {
        return Err("a well-formed gap binding was refused".to_string());
    }
    if !check(&mut manifest, "HEAD~1", None) {
        return Err("a legacy gap binding without base_commit was refused".to_string());
    }
    for (base, commit) in [
        ("", Some("a".repeat(40))),
        ("  ", None),
        ("HEAD~1", Some("a".repeat(39))),
        ("HEAD~1", Some("A".repeat(40))),
        ("HEAD~1", Some("g".repeat(40))),
        ("HEAD~1", Some(String::new())),
    ] {
        if check(&mut manifest, base, commit.as_deref()) {
            return Err(format!(
                "malformed gap binding accepted: {base:?} {commit:?}"
            ));
        }
    }
    Ok(())
}

/// #22429: gap-bound receipt and verify paths thread manifest focus into
/// check-findings validation so unrelated duplicate canonical gap ids do not
/// refuse retention or verify binding.
#[test]
fn gap_bound_check_findings_paths_allow_unrelated_duplicate_gap_ids() -> Result<(), String> {
    use crate::agent::artifact::{
        RETAINED_BEFORE_SUBJECT, recompute_content_commitment, validate_check_findings_artifact,
        validate_issued_check_findings_commitment, validate_verify_snapshot,
    };
    use crate::app::gap_bound_repair::GAP_BOUND_BEFORE_SNAPSHOT_ROLE;
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeforeRepairAttemptIdentity, BeginRepairAttemptOptions,
        begin_gap_bound_repair_attempt_with_identity,
    };

    let root = test_repo_root("gap-bound-dup-gap-ids")?;
    std::fs::create_dir_all(root.join("test"))
        .map_err(|error| format!("create test dir failed: {error}"))?;
    let test_file = root.join("test/pricing.test.ts");
    std::fs::write(&test_file, "// gap-bound test surface\n")
        .map_err(|error| format!("write {} failed: {error}", test_file.display()))?;
    run_git(&root, &["add", "test/pricing.test.ts"])?;
    run_git(
        &root,
        &[
            "commit",
            "--no-gpg-sign",
            "-m",
            "add typescript test surface",
        ],
    )?;

    let head = crate::agent::artifact::current_git_head(&root)?;
    let producer = env!("CARGO_PKG_VERSION");
    let duplicate_unrelated = "gap:python:shop/core.py:share:return_value:return_value:none";
    let raw = crate::agent::artifact::seal_test_check_findings_document(
        &root,
        producer,
        &head,
        serde_json::json!([
            {"id": "focus", "canonical_gap_id": TS_GAP, "classification": "weakly_exposed",
             "probe": {"file": "src/a.ts", "line": 1}, "missing_discriminators": [{"value": "x"}]},
            {"id": "a", "canonical_gap_id": duplicate_unrelated, "classification": "weakly_exposed",
             "probe": {"file": "shop/core.py", "line": 1}, "missing_discriminators": [{"value": "y"}]},
            {"id": "b", "canonical_gap_id": duplicate_unrelated, "classification": "weakly_exposed",
             "probe": {"file": "shop/core.py", "line": 2}, "missing_discriminators": [{"value": "z"}]}
        ]),
    )?;
    let content_sha256 = recompute_content_commitment(&raw)?;

    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow)
        .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
    let before = workflow.join("before-dup-gaps.json");
    std::fs::write(&before, raw.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", before.display()))?;
    let packet = workflow.join("gap-packet.json");
    let baseline = workflow.join("baseline.json");
    let packet_text = typescript_gap_packet("test/pricing.test.ts")?;
    std::fs::write(&packet, packet_text.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
    let policy = edit_cage_policy_from_packet(&packet_text, TS_GAP)?;
    write_edit_cage_baseline(&root, &baseline, &policy)?;

    let identity = BeforeRepairAttemptIdentity::prepare(&root, TS_GAP)?;
    let prepared = begin_gap_bound_repair_attempt_with_identity(
        BeginRepairAttemptOptions {
            root: &root,
            root_argument: &root,
            seam_id: TS_GAP,
            sources: &[
                BeforeArtifactSource {
                    role: "before_check_findings",
                    path: &before,
                },
                BeforeArtifactSource {
                    role: "agent_packet",
                    path: &packet,
                },
                BeforeArtifactSource {
                    role: "edit_cage_baseline",
                    path: &baseline,
                },
            ],
            expected_repository_head: None,
            next_command_suffix: None,
            store: None,
        },
        &identity,
        RepairAttemptGapBinding {
            base: "HEAD~1".to_string(),
            base_commit: Some(head.clone()),
        },
    )?;

    let focus =
        manifest_focus_gap_id(&prepared.manifest).ok_or("gap-bound manifest lost focus gap id")?;
    assert_eq!(focus, TS_GAP);

    validate_check_findings_artifact(&root, &raw, "retained after", Some(focus))?;
    validate_issued_check_findings_commitment(
        &root,
        &raw,
        "retained after",
        producer,
        Some(focus),
    )?;
    validate_verify_snapshot(&root, &raw, RETAINED_BEFORE_SUBJECT, Some(focus))?;

    let before_artifact =
        find_manifest_artifact(&prepared.manifest, GAP_BOUND_BEFORE_SNAPSHOT_ROLE)?;
    validate_verify_binding_from(
        &root,
        None,
        prepared.manifest.repair_attempt_id.as_str(),
        &before_artifact.path,
        &content_sha256,
    )?;

    // Without the focus gap, each check refuses the unrelated duplicate, and
    // says so.
    for refused in [
        validate_check_findings_artifact(&root, &raw, "retained after", None).err(),
        validate_issued_check_findings_commitment(&root, &raw, "retained after", producer, None)
            .err(),
        validate_verify_snapshot(&root, &raw, RETAINED_BEFORE_SUBJECT, None).err(),
    ] {
        let refused = refused.unwrap_or_default();
        assert!(refused.contains("more than once"), "{refused}");
    }

    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #9103: recovery narration for a gap-bound attempt names `--gap-id` and
/// `--base`, never a `--seam-id` the Rust inventory cannot resolve.
#[test]
fn gap_bound_recovery_text_names_the_gap_start_not_a_seam() -> Result<(), String> {
    let recovery = diverged_head_recovery_for_subject(
        ".",
        "attempt-1",
        TS_GAP,
        "aaaa",
        "bbbb",
        "",
        Some("HEAD~1"),
    );
    let text = recovery.lines().join("\n");
    if text.contains("--seam-id")
        || !text.contains(&format!(
            "--gap-id {TS_GAP} --base {} --root",
            shell_arg("HEAD~1")
        ))
    {
        return Err(format!("recovery is not gap-bound: {text}"));
    }
    // The gap-bound reset reruns the real after phase; the stale "not
    // available yet" manual-verify wording is gone.
    if text.contains("not available yet")
        || text.contains("ripr agent verify --gap-id")
        || !text.contains("--attempt attempt-1 --phase after")
        || text.contains("--store")
    {
        return Err(format!("gap-bound reset is not the real rerun: {text}"));
    }
    // Seam-bound recovery is unchanged.
    let seam = diverged_head_recovery(".", "attempt-1", "seam-1", "aaaa", "bbbb", "");
    if !seam.restart.contains("--seam-id seam-1") || seam.restart.contains("--gap-id") {
        return Err(format!("seam recovery changed: {}", seam.restart));
    }
    Ok(())
}

#[test]
fn cage_policy_refuses_a_non_test_selected_edit_target_before_any_cage() -> Result<(), String> {
    // A gap route's path-shaped `target_file` (`src/...`) can arrive as
    // the packet's allowed surface; the positive test-surface gate must
    // refuse a non-Rust production file with a named diagnostic before
    // any cage policy exists. A production Rust file is the one exception
    // (#5210), and only as an inline-module-confined target (below).
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["src/production.py"],
        "forbidden_files": []
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let error = match edit_cage_policy_from_packet(&rendered, "seam:sample") {
        Err(error) => error,
        Ok(_) => {
            return Err("a production selected edit target constructed a cage policy".to_string());
        }
    };
    for needle in [
        "src/production.py",
        "is not a test surface",
        "no allowed-files list is built",
    ] {
        if !error.contains(needle) {
            return Err(format!("refusal did not name `{needle}`: {error}"));
        }
    }
    // The recommended-test construction route is gated identically.
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "recommended_test": { "file": "src/production.py" }
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    if edit_cage_policy_from_packet(&rendered, "seam:sample").is_ok() {
        return Err("a production recommended test constructed a cage policy".to_string());
    }
    Ok(())
}

/// A forbidden production file named `a\b.rs` on Unix no longer refuses
/// the whole policy: its rule is the path Git reports for that file. A
/// path that may be edited keeps refusing (#15908).
#[cfg(unix)]
#[test]
fn cage_policy_forbids_a_backslash_named_file_by_its_own_path() -> Result<(), String> {
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["tests/pricing.rs"],
        "forbidden_files": ["src/a%5Cb.rs"]
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    let forbidden = policy.forbidden_paths.first().map(|rule| rule.path());
    if forbidden != Some("src/a\\b.rs") {
        return Err(format!("forbidden rule names another file: {forbidden:?}"));
    }
    let rule = policy
        .forbidden_paths
        .first()
        .ok_or_else(|| "no forbidden rule".to_string())?;
    if !rule.matches("src/a\\b.rs") || rule.matches("src/a/b.rs") {
        return Err("the rule must match its own file only".to_string());
    }
    Ok(())
}

/// A packet spells paths in stable path text, so a literal `%` in a file
/// name arrives as `%25`. The cage rules and the baseline capture need
/// the native name: `src/a%25b.rs` names no file on disk.
#[test]
fn cage_policy_decodes_a_percent_escaped_packet_path() -> Result<(), String> {
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["src/a%25b.rs"],
        "forbidden_files": ["src/c%25d.rs"],
        "recommended_test": { "file": "src/a%25b.rs", "target_kind": "new_inline_test_module" }
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    if policy.selected_target.path() != "src/a%b.rs"
        || !policy.inline_test_module_target
        || policy.allowed_edit_surface.first().map(|rule| rule.path()) != Some("src/a%b.rs")
        || policy.forbidden_paths.first().map(|rule| rule.path()) != Some("src/c%d.rs")
        || policy
            .new_test_proposal
            .as_ref()
            .map(|proposal| proposal.file.as_str())
            != Some("src/a%b.rs")
    {
        return Err(format!("packet path was not decoded: {policy:?}"));
    }
    // An escaped backslash is a literal file-name byte, not a separator:
    // it refuses instead of naming `tests/a/b.rs`.
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["tests/a%5Cb.rs"],
        "forbidden_files": []
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    match edit_cage_policy_from_packet(&rendered, "seam:sample") {
        Err(error)
            if error.contains("backslash")
                && error.contains(
                    "rename the file to remove the backslash, then regenerate the packet",
                ) => {}
        other => return Err(format!("escaped backslash was not refused: {other:?}")),
    }
    // A name that is not UTF-8 (only Unix can spell one) refuses with the
    // same recovery: rename, then regenerate the packet.
    #[cfg(unix)]
    {
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/a%FFb.rs"],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        match edit_cage_policy_from_packet(&rendered, "seam:sample") {
            Err(error)
                if error.contains("does not name a UTF-8 path")
                    && error.contains(
                        "rename the file to a UTF-8 name, then regenerate the packet",
                    ) => {}
            other => return Err(format!("non-UTF-8 packet path was not refused: {other:?}")),
        }
    }
    // A gap-ledger packet (TypeScript, Python) carries native spellings:
    // a literal `%25` in its test file name stays as written.
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "source": "gap_decision_ledger",
        "allowed_edit_surface": ["tests/a%25.test.ts"],
        "forbidden_files": []
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    if policy.selected_target.path() != "tests/a%25.test.ts" {
        return Err(format!("gap-ledger packet path was decoded: {policy:?}"));
    }
    // The envelope's marker alone keeps the inner packet's spelling.
    let inner = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["tests/a%25.test.ts"],
        "forbidden_files": []
    });
    let envelope = serde_json::json!({
        "source": "gap_decision_ledger",
        "packets": [inner],
    });
    let rendered = serde_json::to_string(&envelope).map_err(|error| error.to_string())?;
    let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    if policy.selected_target.path() != "tests/a%25.test.ts" {
        return Err(format!("gap-ledger envelope path was decoded: {policy:?}"));
    }
    // A Rust gap-ledger record carries stable path text, so it decodes.
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "source": "gap_decision_ledger",
        "language": "rust",
        "allowed_edit_surface": ["tests/100%25.rs"],
        "forbidden_files": []
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    if policy.selected_target.path() != "tests/100%.rs" {
        return Err(format!(
            "Rust gap-ledger packet path was not decoded: {policy:?}"
        ));
    }
    // A test-surface path in the recommended-test form decodes too.
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "recommended_test": { "file": "tests/100%25.rs" }
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    if policy.selected_target.path() != "tests/100%.rs" || policy.inline_test_module_target {
        return Err(format!("recommended test path was not decoded: {policy:?}"));
    }
    Ok(())
}

/// #5210: a production Rust file may be the selected target only as an
/// inline-module-confined target, which the baseline capture and the
/// after-phase region validator then enforce. It never widens to a second
/// allowed path, and a test-surface target is never confined.
#[test]
fn cage_policy_confines_a_production_rust_target_to_its_inline_test_module() -> Result<(), String> {
    for packet in [
        serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["src/lib.rs"],
            "forbidden_files": []
        }),
        serde_json::json!({
            "seam_id": "seam:sample",
            "recommended_test": { "file": "src/lib.rs" }
        }),
    ] {
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
        if !policy.inline_test_module_target || policy.selected_target.path() != "src/lib.rs" {
            return Err(format!(
                "production Rust target was not confined: {policy:?}"
            ));
        }
    }
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["tests/pricing.rs"],
        "forbidden_files": []
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    if edit_cage_policy_from_packet(&rendered, "seam:sample")?.inline_test_module_target {
        return Err("a test-surface target must not be inline-confined".to_string());
    }
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["src/lib.rs", "src/other.rs"],
        "forbidden_files": []
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    match edit_cage_policy_from_packet(&rendered, "seam:sample") {
        Err(error) if error.contains("src/other.rs") => Ok(()),
        other => Err(format!(
            "a second production path must stay refused, got {other:?}"
        )),
    }
}

#[test]
fn cage_policy_proceeds_for_test_surface_selected_edit_targets() -> Result<(), String> {
    // A focused test file under `tests/` proceeds, and so does a
    // test-surface helper: the `tests` path component is the positive
    // signal, independent of the file-name convention. TypeScript
    // conventions are accepted only when that adapter is compiled.
    let mut targets = vec!["tests/pricing.rs", "tests/helpers/mod.rs", "test/smoke.py"];
    #[cfg(feature = "lang-typescript")]
    {
        targets.push("src/cart.test.ts");
        targets.push("src/__tests__/Header.tsx");
    }
    for target in targets {
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": [target],
            "forbidden_files": []
        });
        let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
        let policy = edit_cage_policy_from_packet(&rendered, "seam:sample")
            .map_err(|error| format!("test target `{target}` was refused: {error}"))?;
        if policy.selected_target.path() != target {
            return Err(format!(
                "selected target `{}` does not match `{target}`",
                policy.selected_target.path()
            ));
        }
        // A Rust repair runs Cargo: its build directory and the
        // workspace-root lockfile it may generate are declared build
        // state. A Python repair declares neither.
        let rust = target.ends_with(".rs");
        let expected_lockfile = if rust {
            Some(crate::edit_cage::CagePathRule::exact(
                CARGO_WORKSPACE_LOCKFILE,
            )?)
        } else {
            None
        };
        if policy.untracked_build_lockfile != expected_lockfile
            || policy.ignored_build_output.is_some() != rust
        {
            return Err(format!(
                "`{target}` declared build state {:?} / {:?}",
                policy.untracked_build_lockfile, policy.ignored_build_output
            ));
        }
    }
    Ok(())
}

#[test]
fn cage_policy_includes_explicit_store_outside_target_ripr() -> Result<(), String> {
    let packet = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["tests/target.rs"],
        "forbidden_files": []
    });
    let rendered = serde_json::to_string(&packet).map_err(|error| error.to_string())?;
    let mut covered = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    include_explicit_store_operational_write(
        &mut covered,
        Path::new("/repo"),
        Some(Path::new("target/ripr/alt-attempts")),
        None,
    )?;
    if covered.expected_operational_writes.len() != 1
        || covered.expected_operational_writes[0].path() != "target/ripr"
    {
        return Err(format!(
            "store under target/ripr must stay covered by the existing subtree: {:?}",
            covered
                .expected_operational_writes
                .iter()
                .map(crate::edit_cage::CagePathRule::path)
                .collect::<Vec<_>>()
        ));
    }

    let attempt = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")?;
    let mut outside = edit_cage_policy_from_packet(&rendered, "seam:sample")?;
    include_explicit_store_operational_write(
        &mut outside,
        Path::new("/repo"),
        Some(Path::new(".ripr/attempts")),
        Some(&attempt),
    )?;
    let scoped = format!(".ripr/attempts/{}", attempt.as_str());
    let paths = outside
        .expected_operational_writes
        .iter()
        .map(crate::edit_cage::CagePathRule::path)
        .collect::<Vec<_>>();
    if !paths.contains(&"target/ripr") || !paths.contains(&scoped.as_str()) {
        return Err(format!(
            "explicit store outside target/ripr must be an operational write: {paths:?}"
        ));
    }
    if !outside.allows_path(&format!("{scoped}/attempt.json")) {
        return Err(
            "explicit store attempt path was not admitted as an operational write".to_string(),
        );
    }
    if outside.allows_path(".ripr/attempts/other-attempt/attempt.json") {
        return Err("explicit store operational write covered the whole store subtree".to_string());
    }
    Ok(())
}

#[test]
fn diverged_head_recovery_repeats_explicit_store_on_follow_up_commands() -> Result<(), String> {
    let recovery = diverged_head_recovery(
        ".",
        "repair-attempt-0123456789abcdef01234567",
        "seam:sample",
        "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
        " --store .ripr/attempts",
    );
    for line in recovery.lines() {
        if line.contains("ripr agent repair") && !line.contains("--store .ripr/attempts") {
            return Err(format!("recovery command lost --store: {line}"));
        }
    }
    if !recovery.reset.contains("--phase after")
        || !recovery.restart.contains("--phase before")
        || !recovery.reset.contains("--store .ripr/attempts")
        || !recovery.restart.contains("--store .ripr/attempts")
    {
        return Err(format!(
            "diverged recovery lost store identity: reset={} restart={}",
            recovery.reset, recovery.restart
        ));
    }
    Ok(())
}

#[test]
fn after_phase_not_awaiting_error_names_explicit_store() -> Result<(), String> {
    let root = test_root("after-store")?;
    let mut manifest = sample_manifest(&root)?;
    manifest.state = RepairAttemptState::ReadyToFinish;
    manifest.after = Some(RepairAttemptAfter {
        attempt_id: manifest.repair_attempt_id.clone(),
        repository_head: manifest.repository_head.clone(),
        delta_sha256: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            .to_string(),
        delta_binding: None,
        receipt_projection_predecessor: None,
        focused_result: None,
        packet_sha256: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            .to_string(),
        line_ending_only_paths: Vec::new(),
        current: true,
        verdict: crate::edit_cage::EditCageVerdict {
            status: crate::edit_cage::EditCageVerdictStatus::Compliant,
            changed_paths: Vec::new(),
            violations: Vec::new(),
        },
    });
    manifest.store = Some(RepairAttemptStoreIdentity {
        schema_version: store::REPAIR_ATTEMPT_STORE_SCHEMA_VERSION.to_string(),
        location_class: store::RepairAttemptStoreLocationClass::ExplicitRepository,
        locator: ".ripr/attempts".to_string(),
    });
    let error = after_phase_not_awaiting_error(".", &manifest);
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if !error.contains("--store") || !error.contains(".ripr/attempts") {
        return Err(format!("finished-attempt recovery lost --store: {error}"));
    }
    let expected_receipt = format!(".ripr/attempts/{}", manifest.repair_attempt_id.as_str());
    if !error.contains(&expected_receipt) {
        return Err(format!(
            "finished-attempt recovery named the wrong retained receipt directory: {error}"
        ));
    }
    if !error.contains("ripr agent status") || !error.contains("--phase before") {
        return Err(format!(
            "finished-attempt recovery lost follow-up commands: {error}"
        ));
    }
    Ok(())
}

#[test]
fn repair_attempt_schema_carries_terminal_after_contract() -> Result<(), String> {
    let path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schemas/ripr/repair-attempt.schema.json");
    let schema: serde_json::Value = serde_json::from_slice(
        &std::fs::read(&path).map_err(|error| format!("read schema failed: {error}"))?,
    )
    .map_err(|error| format!("decode schema failed: {error}"))?;
    let states = schema["properties"]["state"]["enum"]
        .as_array()
        .ok_or_else(|| "schema state enum missing".to_string())?;
    for state in [
        "awaiting_edit",
        "ready_to_finish",
        "stale",
        "incomparable",
        "failed",
    ] {
        if !states.iter().any(|value| value == state) {
            return Err(format!("schema omitted state {state}"));
        }
    }
    if schema["$defs"]["after"].is_null() {
        return Err("schema omitted terminal after definition".to_string());
    }
    let required = schema["$defs"]["after"]["required"]
        .as_array()
        .ok_or_else(|| "schema after required list missing".to_string())?;
    if !required.iter().any(|value| value == "attempt_id") {
        return Err("schema after omitted durable attempt_id".to_string());
    }
    let versions = schema["$defs"]["after"]["properties"]["delta_binding"]["enum"]
        .as_array()
        .ok_or_else(|| "schema delta binding enum missing".to_string())?;
    if !versions.iter().any(|value| value == "path-state-v1")
        || !versions.iter().any(serde_json::Value::is_null)
    {
        return Err("schema does not admit the current and legacy binding forms".to_string());
    }
    let witness =
        &schema["$defs"]["after"]["properties"]["receipt_projection_predecessor"]["anyOf"][1];
    if witness["additionalProperties"] != false
        || witness["properties"]["kind"]["enum"] != serde_json::json!(["added", "modified"])
        || witness["required"] != serde_json::json!(["attempt_id", "kind", "executable"])
        || required
            .iter()
            .any(|value| value == "receipt_projection_predecessor")
    {
        return Err(
            "schema must carry the optional exact receipt predecessor contract".to_string(),
        );
    }
    Ok(())
}

#[test]
fn manifest_write_is_atomic_and_round_trips() -> Result<(), String> {
    let root = test_root("manifest")?;
    let manifest = sample_manifest(&root)?;
    let path = write_repair_attempt_manifest(&prepared_store(&root)?, &manifest)?;
    let raw = std::fs::read_to_string(&path)
        .map_err(|error| format!("read {} failed: {error}", path.display()))?;
    let decoded: RepairAttemptManifest = serde_json::from_str(&raw)
        .map_err(|error| format!("decode repair attempt manifest failed: {error}"))?;
    if decoded != manifest {
        return Err("repair attempt manifest changed during round trip".to_string());
    }
    let mut unknown_top_level = serde_json::to_value(&manifest)
        .map_err(|error| format!("encode manifest for unknown-field test failed: {error}"))?;
    unknown_top_level["unexpected"] = serde_json::Value::Bool(true);
    if serde_json::from_value::<RepairAttemptManifest>(unknown_top_level).is_ok() {
        return Err("manifest decoder accepted an unknown top-level field".to_string());
    }
    let mut unknown_artifact = serde_json::to_value(&manifest)
        .map_err(|error| format!("encode artifact for unknown-field test failed: {error}"))?;
    unknown_artifact["artifacts"][0]["unexpected"] = serde_json::Value::Bool(true);
    if serde_json::from_value::<RepairAttemptManifest>(unknown_artifact).is_ok() {
        return Err("manifest decoder accepted an unknown artifact field".to_string());
    }
    let leftovers = std::fs::read_dir(
        path.parent()
            .ok_or_else(|| "repair attempt manifest has no parent directory".to_string())?,
    )
    .map_err(|error| format!("read manifest directory failed: {error}"))?
    .filter_map(Result::ok)
    .filter(|entry| entry.file_name().to_string_lossy().contains("tmp-"))
    .count();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if leftovers != 0 {
        return Err(format!(
            "atomic manifest write left {leftovers} temporary files"
        ));
    }
    Ok(())
}

/// #20775: the before commitment is written ahead of the manifest. A
/// failed (or interrupted) commitment write leaves no manifest, so the
/// inventory never holds a row missing its commitment, which made every
/// later `ripr continue` refuse.
#[test]
fn a_failed_commitment_write_leaves_no_manifest() -> Result<(), String> {
    let root = test_root("commitment-first")?;
    let manifest = sample_manifest(&root)?;
    let store = prepared_store(&root)?;
    let directory = store.attempt_directory(&manifest.repair_attempt_id);
    // A directory where the commitment file goes makes its read fail.
    std::fs::create_dir_all(directory.join(REPAIR_ATTEMPT_COMMITMENT))
        .map_err(|error| format!("plant commitment directory failed: {error}"))?;
    let written = write_repair_attempt_manifest(&store, &manifest);
    let manifest_left = directory.join(REPAIR_ATTEMPT_MANIFEST).exists();
    let inventory = inventory_repair_attempts_in(&store)?;
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if written.is_ok() {
        return Err("the manifest write must refuse an unreadable commitment".to_string());
    }
    if manifest_left {
        return Err("a manifest was published without its commitment".to_string());
    }
    if !inventory.is_empty() {
        return Err(format!(
            "a commitment-only directory must stay out of the inventory, got {inventory:?}"
        ));
    }
    Ok(())
}

#[test]
fn a_written_awaiting_attempt_carries_its_commitment() -> Result<(), String> {
    let root = test_root("commitment-written")?;
    let manifest = sample_manifest(&root)?;
    let store = prepared_store(&root)?;
    write_repair_attempt_manifest(&store, &manifest)?;
    let directory = store.attempt_directory(&manifest.repair_attempt_id);
    let commitment = std::fs::read_to_string(directory.join(REPAIR_ATTEMPT_COMMITMENT));
    let manifest_present = directory.join(REPAIR_ATTEMPT_MANIFEST).is_file();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    let commitment = commitment.map_err(|error| format!("read commitment failed: {error}"))?;
    if !manifest_present || commitment.trim() != sha256_bytes(&manifest_before_bytes(&manifest)?) {
        return Err(
            "an awaiting attempt must hold its manifest and matching commitment".to_string(),
        );
    }
    Ok(())
}

#[test]
fn staged_artifacts_are_isolated_and_digest_bound() -> Result<(), String> {
    let root = test_root("artifacts")?;
    let source = root.join("before.json");
    std::fs::write(&source, b"{}")
        .map_err(|error| format!("write {} failed: {error}", source.display()))?;
    let manifest = sample_manifest(&root)?;
    let attempt_directory = repair_attempt_directory(&root, &manifest.repair_attempt_id);
    let artifacts = stage_before_artifacts(
        &root,
        &attempt_directory,
        &[BeforeArtifactSource {
            role: "before_snapshot",
            path: &source,
        }],
    )?;
    if artifacts.len() != 1
        || artifacts[0].bytes != 2
        || artifacts[0].sha256 != sha256_bytes(b"{}")
        || !root.join(&artifacts[0].path).is_file()
    {
        return Err(format!("unexpected staged artifact: {artifacts:?}"));
    }
    let staging_leftovers = std::fs::read_dir(&attempt_directory)
        .map_err(|error| format!("read attempt directory failed: {error}"))?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains("tmp-"))
        .count();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if staging_leftovers != 0 {
        return Err(format!(
            "staging left {staging_leftovers} temporary entries in the attempt directory"
        ));
    }
    Ok(())
}

#[test]
fn repair_attempt_id_rejects_uppercase_and_preserves_value() -> Result<(), String> {
    let canonical = "repair-attempt-0123456789abcdef01234567";
    let parsed = RepairAttemptId::parse(canonical)?;
    if parsed.as_str() != canonical {
        return Err(format!(
            "repair attempt ID was rewritten during parse: {}",
            parsed.as_str()
        ));
    }
    if RepairAttemptId::parse("repair-attempt-0123456789ABCDEF01234567").is_ok() {
        return Err("uppercase repair attempt ID was accepted".to_string());
    }
    if RepairAttemptId::parse("repair-attempt-0123456789abcdef0123456").is_ok() {
        return Err("short repair attempt ID was accepted".to_string());
    }
    Ok(())
}

type ManifestMutation = (&'static str, fn(&mut RepairAttemptManifest));

#[test]
fn validate_manifest_accepts_sample_and_rejects_each_schema_invariant() -> Result<(), String> {
    let root = test_root("validate")?;
    validate_manifest(&sample_manifest(&root)?)
        .map_err(|error| format!("sample manifest was rejected: {error}"))?;
    let cases: Vec<ManifestMutation> = vec![
        ("schema_version is not 0.1", |manifest| {
            manifest.schema_version = "9.9".to_string();
        }),
        ("kind is not repair_attempt", |manifest| {
            manifest.kind = "repair_attempts".to_string();
        }),
        ("repair_attempt_id has uppercase hex", |manifest| {
            manifest.repair_attempt_id =
                RepairAttemptId("repair-attempt-0123456789ABCDEF01234567".to_string());
        }),
        ("repair_attempt_id has wrong length", |manifest| {
            manifest.repair_attempt_id = RepairAttemptId("repair-attempt-0123".to_string());
        }),
        ("terminal state is missing after", |manifest| {
            manifest.state = RepairAttemptState::ReadyToFinish;
        }),
        ("root is empty", |manifest| {
            manifest.root.clear();
        }),
        ("repository_head is not 40 characters", |manifest| {
            manifest.repository_head = "0123".to_string();
        }),
        ("repository_head is not hexadecimal", |manifest| {
            manifest.repository_head = "g".repeat(40);
        }),
        ("producer_version is empty", |manifest| {
            manifest.producer_version.clear();
        }),
        ("seam_id is empty", |manifest| {
            manifest.seam_id.clear();
        }),
        ("artifacts is empty", |manifest| {
            manifest.artifacts.clear();
        }),
        ("next_command is empty", |manifest| {
            manifest.next_command.clear();
        }),
        ("artifact role is blank", |manifest| {
            manifest.artifacts[0].role.clear();
        }),
        ("artifact path is blank", |manifest| {
            manifest.artifacts[0].path.clear();
        }),
        ("artifact role is duplicated", |manifest| {
            let mut duplicate = manifest.artifacts[0].clone();
            duplicate.path = "target/ripr/repair-attempts/sample/artifacts/other.json".to_string();
            manifest.artifacts.push(duplicate);
        }),
        ("artifact path is duplicated", |manifest| {
            let mut duplicate = manifest.artifacts[0].clone();
            duplicate.role = "other_snapshot".to_string();
            manifest.artifacts.push(duplicate);
        }),
        ("artifact sha256 is missing the prefix", |manifest| {
            manifest.artifacts[0].sha256 =
                "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string();
        }),
        ("artifact sha256 has the wrong length", |manifest| {
            manifest.artifacts[0].sha256 = "sha256:0123".to_string();
        }),
        ("artifact sha256 has uppercase hex", |manifest| {
            manifest.artifacts[0].sha256 = format!("sha256:{}", "A".repeat(64));
        }),
        ("limitations entry is empty", |manifest| {
            manifest.limitations = vec![String::new()];
        }),
        ("non_claims is empty", |manifest| {
            manifest.non_claims.clear();
        }),
        ("non_claims entry is empty", |manifest| {
            manifest.non_claims = vec![String::new()];
        }),
        ("nested store schema_version is not 0.1", |manifest| {
            manifest.store = Some(RepairAttemptStoreIdentity {
                schema_version: "9.9".to_string(),
                location_class: store::RepairAttemptStoreLocationClass::ExplicitRepository,
                locator: "target/ripr/alt-attempts".to_string(),
            });
        }),
    ];
    for (name, mutate) in cases {
        let mut manifest = sample_manifest(&root)?;
        mutate(&mut manifest);
        if validate_manifest(&manifest).is_ok() {
            std::fs::remove_dir_all(&root)
                .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
            return Err(format!("validate_manifest accepted invalid case: {name}"));
        }
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

fn terminal_artifact(role: &str) -> RepairAttemptArtifact {
    RepairAttemptArtifact {
        role: role.to_string(),
        path: format!("target/ripr/repair-attempts/sample/artifacts/{role}.json"),
        sha256: "sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef"
            .to_string(),
        bytes: 2,
    }
}

#[test]
fn a_gap_attempt_accepts_one_optional_focused_result_but_no_other_extra_role() -> Result<(), String>
{
    let root = test_root("terminal-roles")?;
    let gap_roles = [
        TERMINAL_RECEIPT_ROLE,
        TERMINAL_VERIFY_ROLE,
        TERMINAL_GAP_AFTER_ROLE,
    ];
    let build = |roles: &[&str]| -> Result<RepairAttemptManifest, String> {
        let mut manifest = sample_manifest(&root)?;
        manifest.gap_binding = Some(RepairAttemptGapBinding {
            base: "HEAD~1".to_string(),
            base_commit: Some("0123456789abcdef0123456789abcdef01234567".to_string()),
        });
        manifest.terminal_artifacts = roles.iter().map(|r| terminal_artifact(r)).collect();
        Ok(manifest)
    };
    let mut with_focused = gap_roles.to_vec();
    with_focused.push(TERMINAL_FOCUSED_RUN_ROLE);
    let mut with_foreign = gap_roles.to_vec();
    with_foreign.push("foreign_role");
    let outcome = (|| {
        validate_manifest(&build(&gap_roles)?)
            .map_err(|e| format!("three gap roles refused: {e}"))?;
        validate_manifest(&build(&with_focused)?)
            .map_err(|e| format!("gap roles plus focused result refused: {e}"))?;
        if validate_manifest(&build(&with_foreign)?).is_ok() {
            return Err("a foreign terminal role was accepted".to_string());
        }
        if validate_manifest(&build(&[
            TERMINAL_GAP_AFTER_ROLE,
            TERMINAL_FOCUSED_RUN_ROLE,
        ])?)
        .is_ok()
        {
            return Err("the focused result stood in for a required gap role".to_string());
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    outcome
}

#[test]
fn focused_restore_refuses_another_finish_or_committed_evidence() -> Result<(), String> {
    let root = test_repo_root("focused-restore-custody")?;
    let outcome = (|| -> Result<(), String> {
        let prepared = prepare_sample_attempt(&root, "seam:sample", "focused-restore")?;
        let attempt_id = prepared.manifest.repair_attempt_id.clone();
        let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
        let source = "#[test]\nfn focused() {}\n";
        std::fs::create_dir_all(root.join("tests")).map_err(|error| error.to_string())?;
        std::fs::write(root.join("tests/target.rs"), source).map_err(|error| error.to_string())?;
        let focused = FocusedResultIdentity {
            head: crate::agent::artifact::current_git_head(&root)?,
            file: "tests/target.rs".to_string(),
            worktree_digest: crate::edit_cage::inline_test_region::digest_bytes(source.as_bytes()),
            record: "validated focused record\n".to_string(),
        };
        let after = finish_repair_attempt_with_workflow_backups_from(
            &root,
            None,
            &attempt_id,
            &resolved.packet_path,
            HeadMovement::AdmitDescendantCommits,
            &[],
            Some(&focused),
        )?;
        let mut other = after.clone();
        other
            .focused_result
            .as_mut()
            .ok_or("missing focused custody")?
            .custody
            .push_str("-other");
        if restore_focused_finish_from(&root, None, &attempt_id, &other).is_ok() {
            return Err("restored a different finish".to_string());
        }
        let receipt = root.join("agent-receipt.json");
        let verify = root.join("agent-verify.json");
        let result = root.join("focused-test-result.json");
        std::fs::write(&receipt, b"receipt").map_err(|error| error.to_string())?;
        std::fs::write(&verify, b"verify").map_err(|error| error.to_string())?;
        std::fs::write(&result, focused.record.as_bytes()).map_err(|error| error.to_string())?;
        // This isolated custody unit supplies synthetic receipt bytes; seed an
        // accepted outcome solely to exercise retention ownership independently
        // of the real receipt producer's validation.
        let (_, path, mut staged) = open_attempt(&root, None, &attempt_id)?;
        staged.focused_receipt_evaluation = Some(FocusedReceiptEvaluation::Accepted {
            receipt_sha256: sha256_bytes(b"receipt"),
            verify_sha256: sha256_bytes(b"verify"),
        });
        let mut staged_bytes =
            serde_json::to_vec_pretty(&staged).map_err(|error| error.to_string())?;
        staged_bytes.push(b'\n');
        replace_manifest_bytes(&path, &staged_bytes)?;
        let sources = [
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify,
            },
            BeforeArtifactSource {
                role: TERMINAL_FOCUSED_RUN_ROLE,
                path: &result,
            },
        ];
        let (_, first_custody) = retain_terminal_evidence_with_custody_from(
            &root,
            None,
            &attempt_id,
            &sources,
            Some(&after),
        )?;
        let first_custody = first_custody.ok_or("first retention granted no custody")?;
        let (_, reused_custody) = retain_terminal_evidence_with_custody_from(
            &root,
            None,
            &attempt_id,
            &sources,
            Some(&after),
        )?;
        if reused_custody.is_some() {
            return Err("an idempotent second retainer acquired rollback custody".to_string());
        }
        let before = open_attempt(&root, None, &attempt_id)?.2;
        if restore_focused_finish_from(&root, None, &attempt_id, &after).is_ok() {
            return Err("restored over committed terminal evidence".to_string());
        }
        let actual = open_attempt(&root, None, &attempt_id)?.2;
        if actual != before {
            return Err("restore altered the winner's manifest".to_string());
        }
        // Even the original writer loses rollback custody if any other
        // manifest commit lands after its terminal retention.
        let mut changed = actual.clone();
        changed.after_refusal_count = changed.after_refusal_count.saturating_add(1);
        let (_, path, _) = open_attempt(&root, None, &attempt_id)?;
        let mut bytes = serde_json::to_vec_pretty(&changed).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        replace_manifest_bytes(&path, &bytes)?;
        if restore_owned_focused_retention_from(&root, None, &attempt_id, &after, first_custody)
            .is_ok()
        {
            return Err("restored a changed terminal manifest".to_string());
        }
        if open_attempt(&root, None, &attempt_id)?.2 != changed {
            return Err("changed terminal evidence was overwritten".to_string());
        }
        // A finish retained by an older producer has no pending field. Its
        // committed focused artifact remains idempotent, but different bytes
        // must not be substituted on that legacy route either.
        let mut legacy = changed;
        legacy.focused_receipt_evaluation = None;
        legacy
            .after
            .as_mut()
            .ok_or("missing finish")?
            .focused_result = None;
        let (_, path, _) = open_attempt(&root, None, &attempt_id)?;
        let mut bytes = serde_json::to_vec_pretty(&legacy).map_err(|error| error.to_string())?;
        bytes.push(b'\n');
        replace_manifest_bytes(&path, &bytes)?;
        let sources = [
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify,
            },
            BeforeArtifactSource {
                role: TERMINAL_FOCUSED_RUN_ROLE,
                path: &result,
            },
        ];
        retain_terminal_evidence_from(&root, None, &attempt_id, &sources)?;
        std::fs::write(&result, "foreign bytes\n").map_err(|error| error.to_string())?;
        if retain_terminal_evidence_from(&root, None, &attempt_id, &sources).is_ok() {
            return Err("legacy re-retention accepted different focused bytes".to_string());
        }
        Ok(())
    })();
    let removed = std::fs::remove_dir_all(&root).map_err(|error| error.to_string());
    outcome?;
    removed
}

#[test]
fn attempt_directory_reservation_is_exclusive() -> Result<(), String> {
    let root = test_root("reserve")?;
    let attempt_id = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")?;
    let store = prepared_store(&root)?;
    reserve_attempt_directory(&store, &attempt_id)?;
    let second = reserve_attempt_directory(&store, &attempt_id);
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    match second {
        Err(error) if error.contains("already exists") => Ok(()),
        other => Err(format!(
            "second reservation of the same attempt was not rejected: {other:?}"
        )),
    }
}

#[test]
fn write_bytes_atomic_refuses_to_overwrite_a_destination() -> Result<(), String> {
    let root = test_root("immutable")?;
    let path = root.join("attempt.json");
    write_bytes_atomic(&path, b"first")?;
    let second = write_bytes_atomic(&path, b"second");
    let contents =
        std::fs::read(&path).map_err(|error| format!("read {} failed: {error}", path.display()))?;
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if second.is_ok() {
        return Err("immutable repair attempt destination was overwritten".to_string());
    }
    if contents != b"first" {
        return Err("immutable repair attempt destination bytes changed".to_string());
    }
    Ok(())
}

#[test]
fn replace_file_atomically_swaps_in_place_and_fails_without_destroying() -> Result<(), String> {
    let root = test_root("replace")?;
    // An existing destination is replaced in place by the rename itself:
    // no delete step runs, so a reader never observes the path missing
    // and a failed replacement leaves the previous content in place.
    let path = root.join("projection.json");
    replace_file_atomically(&path, b"first")?;
    replace_file_atomically(&path, b"second")?;
    let contents =
        std::fs::read(&path).map_err(|error| format!("read {} failed: {error}", path.display()))?;
    if contents != b"second" {
        return Err("replace_file_atomically did not swap the destination bytes".to_string());
    }
    // No staging residue: every temporary sibling is cleaned up.
    let residue = std::fs::read_dir(&root)
        .map_err(|error| format!("read {} failed: {error}", root.display()))?
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().contains(".tmp-"))
        .count();
    if residue != 0 {
        return Err(format!("replace_file_atomically left {residue} temp files"));
    }
    // A failed replacement (the destination is a directory, so the rename
    // cannot land) returns an error and does not destroy the destination.
    let blocked = root.join("blocked.json");
    std::fs::create_dir(&blocked)
        .map_err(|error| format!("create blocking directory failed: {error}"))?;
    let result = replace_file_atomically(&blocked, b"unlandable");
    let blocked_still_there = blocked.is_dir();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if result.is_ok() {
        return Err("a rename onto a directory destination succeeded".to_string());
    }
    if !blocked_still_there {
        return Err("a failed replacement destroyed the pre-existing destination".to_string());
    }
    Ok(())
}

#[test]
fn failed_begin_leaves_no_orphan_attempt_directory() -> Result<(), String> {
    let root = test_repo_root("orphan")?;
    let missing = root.join("missing-before.json");
    let result = begin_repair_attempt_with(BeginRepairAttemptOptions {
        root: &root,
        root_argument: &root,
        seam_id: "seam:sample",
        sources: &[BeforeArtifactSource {
            role: "before_snapshot",
            path: &missing,
        }],
        expected_repository_head: None,
        next_command_suffix: None,
        store: None,
    });
    if result.is_ok() {
        return Err("begin_repair_attempt accepted a missing artifact source".to_string());
    }
    let attempts_root = root.join(REPAIR_ATTEMPT_DIRECTORY);
    let orphans = std::fs::read_dir(&attempts_root)
        .map_err(|error| format!("read {} failed: {error}", attempts_root.display()))?
        .filter_map(Result::ok)
        .filter(|entry| {
            entry
                .file_name()
                .to_string_lossy()
                .starts_with(REPAIR_ATTEMPT_ID_PREFIX)
        })
        .count();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if orphans != 0 {
        return Err(format!(
            "failed begin_repair_attempt left {orphans} orphan attempt directories"
        ));
    }
    Ok(())
}

#[test]
fn failed_manifest_write_removes_staged_attempt_and_artifacts() -> Result<(), String> {
    // A real repository: the finalize-path head re-verification must pass
    // so the occupied manifest path is what actually forces the publish
    // failure.
    let root = test_repo_root("publish")?;
    let pinned = crate::agent::artifact::current_git_head_identity(&root)?;
    let attempt_id = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")?;
    let store = prepared_store(&root)?;
    let attempt_directory = reserve_attempt_directory(&store, &attempt_id)?;
    let source = root.join("before.json");
    std::fs::write(&source, b"{}")
        .map_err(|error| format!("write {} failed: {error}", source.display()))?;
    // Force the manifest publish to fail after staging succeeds: the
    // manifest destination already exists as a directory, so the
    // exclusive link in write_bytes_atomic fails closed.
    std::fs::create_dir(attempt_directory.join(REPAIR_ATTEMPT_MANIFEST))
        .map_err(|error| format!("create occupied manifest path failed: {error}"))?;
    let result = complete_repair_attempt(
        &store,
        &attempt_directory,
        AttemptPublication {
            root_argument: &root,
            seam_id: "seam:sample",
            repository_identity: pinned,
            expected_repository_head: None,
            created_unix_ms: 1,
            repair_attempt_id: attempt_id,
            sources: &[BeforeArtifactSource {
                role: "before_snapshot",
                path: &source,
            }],
            next_command_suffix: None,
            gap_binding: None,
        },
    );
    let attempt_remaining = attempt_directory.exists();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if result.is_ok() {
        return Err("complete_repair_attempt published over an occupied manifest path".to_string());
    }
    if attempt_remaining {
        return Err(
            "failed manifest write left the attempt directory and staged artifacts behind"
                .to_string(),
        );
    }
    Ok(())
}

/// The begin path re-verifies the pinned head identity after staging
/// (#6822): a pin that predates an A-B-A swap refuses publication even
/// though the commit comparison alone would pass. The stale pin is
/// exactly what the pre-staging read passes after a mid-window swap;
/// movement cannot be injected mid-staging deterministically, so the
/// test drives the real `complete_repair_attempt` (real staging, real
/// finalize re-read) with that stale pin.
#[test]
fn begin_finalize_refuses_a_stale_pin_after_an_a_b_a_swap() -> Result<(), String> {
    let root = test_repo_root("begin-aba")?;
    let pinned = crate::agent::artifact::current_git_head_identity(&root)?;
    let head = pinned.head.clone();
    // A -> B -> A between the pin read and the finalize re-read.
    run_git(
        &root,
        &[
            "commit",
            "--no-gpg-sign",
            "--allow-empty",
            "-qm",
            "interleaved",
        ],
    )?;
    run_git(&root, &["reset", "-q", "--soft", &head])?;
    if crate::agent::artifact::current_git_head(&root)? != head {
        return Err("the swap setup must return HEAD to the same commit".to_string());
    }
    let attempt_id = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234568")?;
    let store = prepared_store(&root)?;
    let attempt_directory = reserve_attempt_directory(&store, &attempt_id)?;
    let source = root.join("before.json");
    std::fs::write(&source, b"{}")
        .map_err(|error| format!("write {} failed: {error}", source.display()))?;
    let result = complete_repair_attempt(
        &store,
        &attempt_directory,
        AttemptPublication {
            root_argument: &root,
            seam_id: "seam:sample",
            repository_identity: pinned,
            expected_repository_head: None,
            created_unix_ms: 1,
            repair_attempt_id: attempt_id,
            sources: &[BeforeArtifactSource {
                role: "before_snapshot",
                path: &source,
            }],
            next_command_suffix: None,
            gap_binding: None,
        },
    );
    let attempt_remaining = attempt_directory.exists();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    match result {
        Err(error) if error.contains("moved during attempt publication") => {}
        Err(error) => {
            return Err(format!(
                "stale pin refused with unexpected error: {error:?}"
            ));
        }
        Ok(_) => {
            return Err(
                "complete_repair_attempt published over a stale pin after an A-B-A swap"
                    .to_string(),
            );
        }
    }
    if attempt_remaining {
        return Err("a refused publish left its attempt directory behind".to_string());
    }
    Ok(())
}

#[test]
fn exact_attempt_selection_survives_same_seam_concurrency() -> Result<(), String> {
    let root = test_repo_root("exact-selection")?;
    let first = prepare_sample_attempt(&root, "seam:sample", "first")?;
    let second = prepare_sample_attempt(&root, "seam:sample", "second")?;

    let exact = resolve_awaiting_repair_attempt(
        &root,
        Some(first.manifest.repair_attempt_id.as_str()),
        None,
    )?;
    if exact.attempt_id != first.manifest.repair_attempt_id
        || exact.seam_id != "seam:sample"
        || !exact
            .before_snapshot_path
            .starts_with(repair_attempt_directory(
                &root,
                &first.manifest.repair_attempt_id,
            ))
        || !exact.packet_path.starts_with(repair_attempt_directory(
            &root,
            &first.manifest.repair_attempt_id,
        ))
    {
        return Err(format!(
            "exact attempt resolved the wrong inputs: {exact:?}"
        ));
    }

    let ambiguous = resolve_awaiting_repair_attempt(&root, None, Some("seam:sample"));
    match ambiguous {
        Err(error) if error.contains("found 2") && error.contains("--attempt") => {}
        other => {
            return Err(format!(
                "same-seam compatibility selection was not rejected: {other:?}"
            ));
        }
    }

    let second_exact = resolve_awaiting_repair_attempt(
        &root,
        Some(second.manifest.repair_attempt_id.as_str()),
        None,
    )?;
    let wrong_packet = finish_repair_attempt(
        &root,
        &first.manifest.repair_attempt_id,
        &second_exact.packet_path,
        HeadMovement::AdmitDescendantCommits,
    );
    match wrong_packet {
        Err(error) if error.contains("retained agent_packet") => {}
        other => {
            return Err(format!(
                "finish accepted another attempt's retained packet: {other:?}"
            ));
        }
    }

    let test_path = root.join("tests/target.rs");
    let test_parent = test_path
        .parent()
        .ok_or_else(|| "test path has no parent".to_string())?;
    std::fs::create_dir_all(test_parent)
        .map_err(|error| format!("create {} failed: {error}", test_parent.display()))?;
    std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
        .map_err(|error| format!("write {} failed: {error}", test_path.display()))?;

    let after = finish_repair_attempt(
        &root,
        &first.manifest.repair_attempt_id,
        &exact.packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    if after.attempt_id != first.manifest.repair_attempt_id
        || !after.current
        || after.verdict.status != crate::edit_cage::EditCageVerdictStatus::Compliant
    {
        return Err(format!("unexpected exact finish result: {after:?}"));
    }
    let (_, _, first_manifest) = open_attempt(&root, None, &first.manifest.repair_attempt_id)?;
    let (_, _, second_manifest) = open_attempt(&root, None, &second.manifest.repair_attempt_id)?;
    if first_manifest.state != RepairAttemptState::ReadyToFinish
        || second_manifest.state != RepairAttemptState::AwaitingEdit
    {
        return Err(format!(
            "exact finish changed the wrong attempt states: first={:?}, second={:?}",
            first_manifest.state, second_manifest.state
        ));
    }

    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

#[test]
fn expected_head_mismatch_refuses_before_any_attempt_is_published() -> Result<(), String> {
    let root = test_repo_root("head-gate")?;
    let actual_head = crate::agent::artifact::current_git_head(&root)?;
    let source = root.join("before.json");
    std::fs::write(&source, b"{}")
        .map_err(|error| format!("write {} failed: {error}", source.display()))?;

    // The binding's head pin no longer matches the repository HEAD (HEAD
    // moved after the binding was read): the publication refuses with a
    // typed error BEFORE the attempt directory is reserved, so no
    // awaiting_edit attempt from a mismatched tree can survive.
    let drifted_pin = "1111111111111111111111111111111111111111";
    let mismatch = begin_repair_attempt_with(BeginRepairAttemptOptions {
        root: &root,
        root_argument: &root,
        seam_id: "seam:sample",
        sources: &[BeforeArtifactSource {
            role: "before_snapshot",
            path: &source,
        }],
        expected_repository_head: Some(drifted_pin),
        next_command_suffix: None,
        store: None,
    });
    match mismatch {
        Err(error) if error.contains("head moved") => {}
        other => {
            return Err(format!(
                "a drifted head pin was not refused before publication: {other:?}"
            ));
        }
    }
    let attempts_root = root.join(REPAIR_ATTEMPT_DIRECTORY);
    let survivors = if attempts_root.is_dir() {
        std::fs::read_dir(&attempts_root)
            .map_err(|error| format!("read {} failed: {error}", attempts_root.display()))?
            .filter_map(Result::ok)
            .filter(|entry| {
                entry
                    .file_name()
                    .to_string_lossy()
                    .starts_with(REPAIR_ATTEMPT_ID_PREFIX)
            })
            .count()
    } else {
        0
    };
    if survivors != 0 {
        return Err(format!(
            "a head-mismatch refusal left {survivors} attempt directories behind"
        ));
    }

    // The matching pin publishes, and the trust-bound suffix rides in the
    // published follow-up command.
    let published = begin_repair_attempt_with(BeginRepairAttemptOptions {
        root: &root,
        root_argument: &root,
        seam_id: "seam:sample",
        sources: &[BeforeArtifactSource {
            role: "before_snapshot",
            path: &source,
        }],
        expected_repository_head: Some(&actual_head),
        next_command_suffix: Some(
            " --edit-authorized --edit-authority <operator-or-agent-identity>",
        ),
        store: None,
    })?;
    for fragment in ["--edit-authorized", "--edit-authority"] {
        if !published.manifest.next_command.contains(fragment) {
            return Err(format!(
                "the trust-bound follow-up command does not name `{fragment}`: {}",
                published.manifest.next_command
            ));
        }
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #11458: the pre-inventory preflight names only plain production
/// paths. Canonical test surfaces, the `tests`/`test`/`__tests__`
/// layout, `conftest.*`, an inline `#[cfg(test)]` module, and any
/// unreadable or oversized path fall through to the exact policy check,
/// so the preflight can only refuse early what that check would refuse
/// late.
#[test]
fn dirty_premise_preflight_only_names_plain_production_paths() -> Result<(), String> {
    let root = test_repo_root("dirty-preflight")?;
    let result = (|| -> Result<(), String> {
        for (name, content) in [
            ("src/lib.rs", "pub fn f() {}\n"),
            ("src/main.py", "def f():\n    return 1\n"),
            ("src/pricing.ts", "export function f() { return 1; }\n"),
        ] {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, content).map_err(|e| e.to_string())?;
            if !dirty_path_cannot_be_repair_target(&root, name) {
                return Err(format!("preflight must name {name}"));
            }
        }
        for name in [
            "src/inline.rs",
            "tests/pricing.rs",
            "src/lib_test.rs",
            "conftest.py",
            "conftest.pyc",
            "src/missing.rs",
        ] {
            if dirty_path_cannot_be_repair_target(&root, name) {
                return Err(format!("preflight must not name {name}"));
            }
        }
        // An oversized production-shaped file falls through instead of
        // being sniffed: the bound only costs earliness, never correctness.
        let big = root.join("src/big.rs");
        std::fs::write(&big, "x\n".repeat(300 * 1024)).map_err(|e| e.to_string())?;
        if dirty_path_cannot_be_repair_target(&root, "src/big.rs") {
            return Err("preflight must not name src/big.rs".to_string());
        }
        // A symlinked production path is not followed by the sniff: the
        // later checks name the more specific cause (decision recorded
        // on #11734).
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(root.join("src/main.py"), root.join("src/linked.py"))
                .map_err(|e| e.to_string())?;
            if dirty_path_cannot_be_repair_target(&root, "src/linked.py") {
                return Err("preflight must not name symlinked src/linked.py".to_string());
            }
        }
        // The inline `#[cfg(test)]` module reads as a test target even
        // though the file itself is production-shaped (#5210).
        std::fs::write(root.join("src/inline.rs"), "#[cfg(test)]\nmod t {}\n")
            .map_err(|e| e.to_string())?;
        if dirty_path_cannot_be_repair_target(&root, "src/inline.rs") {
            return Err("preflight must not name src/inline.rs".to_string());
        }
        // Multiline `#[cfg(test)]` must defer the same way (#11808).
        std::fs::write(
            root.join("src/multiline_inline.rs"),
            "#[cfg(\n    test\n)]\nmod t {}\n",
        )
        .map_err(|e| e.to_string())?;
        if dirty_path_cannot_be_repair_target(&root, "src/multiline_inline.rs") {
            return Err("preflight must not name src/multiline_inline.rs".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn file_content_plain_test_gate_recognises_multiline_cfg_test() {
    assert!(file_content_contains_plain_test_gate(
        "#[cfg(test)]\nmod t {}\n"
    ));
    assert!(file_content_contains_plain_test_gate(
        "#[cfg(\n    test\n)]\nmod t {}\n"
    ));
    assert!(!file_content_contains_plain_test_gate(
        "#[cfg(\n    feature = \"slow\"\n)]\nmod t {}\n"
    ));
}

#[test]
fn multiline_gate_ignores_brackets_in_comments_and_literals() {
    for source in [
        "#[cfg(/* ] */\n test)]\nmod tests {}",
        "#[cfg(/* [ /* ] */ ] */\n test)]\nmod tests {}",
        "#[doc = r#\"[ ]\"#]\n#[cfg(\n test)]\nmod tests {}",
        "é\n#[cfg(// ]\n test)]\nmod tests {}",
    ] {
        assert!(file_content_contains_plain_test_gate(source), "{source}");
    }
    assert!(!file_content_contains_plain_test_gate(
        "#[cfg(\nfeature = \"slow]\"\n)]"
    ));
    assert!(file_content_contains_plain_test_gate("#[cfg(\n test"));
    assert!(file_content_contains_plain_test_gate(
        "const X: &str = \"#[\";\n#[cfg(\n test)]\nmod tests {}\nconst Y: &str = \"]\";"
    ));
}

/// #11458: TypeScript adapter test conventions (`*.spec.*`, `test-*`,
/// `*.test-d.*`, `*.cy.*`) defer to the canonical `is_test_surface_path`
/// taxonomy rather than a second local list. Gated on the adapter
/// feature: without it these names are production-shaped in that build,
/// matching what its policy gate would refuse.
#[cfg(feature = "lang-typescript")]
#[test]
fn dirty_premise_preflight_defers_to_adapter_test_conventions() -> Result<(), String> {
    let root = test_repo_root("dirty-preflight-ts")?;
    let result = (|| -> Result<(), String> {
        for name in [
            "src/pricing.spec.ts",
            "src/test-cart.ts",
            "src/cart.test-d.ts",
            "src/cart.cy.ts",
        ] {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, "export function f() { return 1; }\n")
                .map_err(|e| e.to_string())?;
            if dirty_path_cannot_be_repair_target(&root, name) {
                return Err(format!("preflight must not name {name}"));
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// #11458: tracked dirt under the default `target/ripr` operational
/// subtree or the configured explicit store subtree defers to the exact
/// policy check, which allows both. The store contrast pins the
/// exemption to the parameter: with no store the same tracked store
/// file is named.
#[test]
fn dirty_premise_preflight_defers_to_operational_write_subtrees() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok;
    let attempt = RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567")?;
    let attempt_dir = format!(".ripr/attempts/{}", attempt.as_str());
    let attempt_manifest = format!("{attempt_dir}/attempt.json");
    let root = test_repo_root("dirty-preflight-ops")?;
    let result = (|| -> Result<(), String> {
        for (name, content) in [
            ("src/lib.rs", "pub fn f() {}\n"),
            (attempt_manifest.as_str(), "{}\n"),
            ("target/ripr/workflow/snap.json", "{}\n"),
        ] {
            let path = root.join(name);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            std::fs::write(&path, content).map_err(|e| e.to_string())?;
        }
        fixture_git_ok(&root, &["add", "-A"])?;
        fixture_git_ok(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
        std::fs::write(root.join("src/lib.rs"), "pub fn f() {}\npub fn g() {}\n")
            .map_err(|e| e.to_string())?;
        std::fs::write(root.join(&attempt_manifest), "{\"a\":1}\n").map_err(|e| e.to_string())?;
        std::fs::write(root.join("target/ripr/workflow/snap.json"), "{\"b\":2}\n")
            .map_err(|e| e.to_string())?;
        let head = crate::agent::artifact::current_git_head(&root)?;
        let plain = conservative_dirty_premise_violations(
            &root,
            &head,
            Some(Path::new(".ripr/attempts")),
            Some(&attempt),
        )?;
        if !plain.contains(&"src/lib.rs".to_string())
            || plain.iter().any(|path| path != "src/lib.rs")
        {
            return Err(format!("only the production path may be named: {plain:?}"));
        }
        let unstored = conservative_dirty_premise_violations(&root, &head, None, None)?;
        if !unstored.contains(&"src/lib.rs".to_string())
            || !unstored.contains(&attempt_manifest)
            || unstored
                .iter()
                .any(|path| path != "src/lib.rs" && path != attempt_manifest.as_str())
        {
            return Err(format!(
                "without the store the store file is named: {unstored:?}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The receipt's tracked-surface check compares with the prepared head,
/// so a production change the attempt committed on top of it is refused
/// even though it is no longer a difference from the current HEAD.
#[test]
fn trusted_surface_includes_changes_committed_after_the_prepared_head() -> Result<(), String> {
    let root = test_repo_root("trusted-surface-commits")?;
    let result = (|| -> Result<(), String> {
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/target.rs"],
            "forbidden_files": []
        });
        let policy = edit_cage_policy_from_packet(
            &serde_json::to_string(&packet).map_err(|error| error.to_string())?,
            "seam:sample",
        )?;
        let prepared_head = crate::agent::artifact::current_git_head(&root)?;
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create tests: {error}"))?;
        std::fs::write(root.join("tests/target.rs"), "#[test]\nfn focused() {}\n")
            .map_err(|error| format!("write test: {error}"))?;
        run_git(&root, &["add", "tests/target.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-qm", "focused test"])?;
        validate_trusted_head_surface(&root, &policy, &[], &prepared_head)
            .map_err(|error| error.message())?;

        std::fs::write(root.join("src.rs"), "pub fn moved() {}\n")
            .map_err(|error| format!("write production file: {error}"))?;
        run_git(&root, &["add", "src.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-qm", "production"])?;
        // Precondition: the production change is not a difference from
        // the current HEAD, only from the prepared head.
        if !git_paths(&root, &["diff", "--name-only", "-z", "HEAD"])?.is_empty() {
            return Err("the production change must be committed".to_string());
        }
        match validate_trusted_head_surface(&root, &policy, &[], &prepared_head) {
            Err(ReceiptBindingError::TrustedSurfaceUntrusted { path }) if path == "src.rs" => {
                Ok(())
            }
            other => Err(format!(
                "a committed production change must block the receipt: {other:?}"
            )),
        }
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The surface inventory's boundary is the allowed edit surface, not
/// worktree cleanliness (#5262): a dirty focused test file inside the
/// allowed surface is the loop's expected mid-loop edit and is not a
/// violation, while the same inventory refuses dirty production content
/// outside it. The before-phase premise gate shares this function, so the
/// production-vs-test boundary is pinned at the shared owner.
#[test]
fn trusted_surface_violations_allow_a_dirty_test_file_and_name_production_only()
-> Result<(), String> {
    let root = test_repo_root("trusted-surface-boundary")?;
    let result = (|| -> Result<(), String> {
        std::fs::create_dir_all(root.join("tests"))
            .map_err(|error| format!("create tests dir: {error}"))?;
        std::fs::write(root.join("tests/target.rs"), "#[test]\nfn focused() {}\n")
            .map_err(|error| format!("write test: {error}"))?;
        run_git(&root, &["add", "tests/target.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-qm", "focused test"])?;
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["tests/target.rs"],
            "forbidden_files": []
        });
        let policy = edit_cage_policy_from_packet(
            &serde_json::to_string(&packet).map_err(|error| error.to_string())?,
            "seam:sample",
        )?;
        let head = crate::agent::artifact::current_git_head(&root)?;

        // A tracked, committed, then dirtied allowed-surface test file is
        // a tracked difference from HEAD that the surface allows.
        std::fs::write(root.join("tests/target.rs"), "#[test]\nfn stronger() {}\n")
            .map_err(|error| format!("edit test: {error}"))?;
        let violations = trusted_head_surface_violations(&root, &policy, &[], &head)?;
        if !violations.is_empty() {
            return Err(format!(
                "a dirty allowed-surface test file must not violate the surface: {violations:?}"
            ));
        }

        // The same dirty test edit plus a tracked, worktree-modified
        // production file violates exactly the production path: the
        // issue's premise is a committed file modified but not
        // recommitted, which untracked content alone would not exercise.
        std::fs::write(root.join("src.rs"), "pub fn base() {}\n")
            .map_err(|error| format!("write production file: {error}"))?;
        run_git(&root, &["add", "src.rs"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-qm", "production"])?;
        std::fs::write(root.join("src.rs"), "pub fn drift() {}\n")
            .map_err(|error| format!("modify production file: {error}"))?;
        let head = crate::agent::artifact::current_git_head(&root)?;
        let violations = trusted_head_surface_violations(&root, &policy, &[], &head)?;
        if violations != vec!["src.rs".to_string()] {
            return Err(format!(
                "dirty production content must be the only violation: {violations:?}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// Builds a repository whose `--root` is the `crate/` subdirectory, with a
/// committed production file at both `crate/src/plain.rs` and the
/// repository-level `src/plain.rs`, then dirties both and one operational
/// file under `crate/target/ripr`.
fn subdir_root_fixture(name: &str) -> Result<(PathBuf, PathBuf), String> {
    let top = test_repo_root(name)?;
    let sub = top.join("crate");
    for file in [
        "crate/src/plain.rs",
        "src/plain.rs",
        "crate/target/ripr/workflow/snap.json",
    ] {
        let path = top.join(file);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, "pub fn f() {}\n").map_err(|e| e.to_string())?;
    }
    run_git(&top, &["add", "-A"])?;
    run_git(&top, &["commit", "--no-gpg-sign", "-qm", "subdir"])?;
    for file in [
        "crate/src/plain.rs",
        "src/plain.rs",
        "crate/target/ripr/workflow/snap.json",
    ] {
        std::fs::write(top.join(file), "pub fn g() {}\n").map_err(|e| e.to_string())?;
    }
    Ok((top, sub))
}

/// #13947: under a subdirectory `--root`, tracked dirty paths are spelled
/// relative to the root. The tracked operational file is exempted (positive),
/// the root's own production file is named root-relative, and the
/// repository-level namesake is named outside the root rather than
/// collapsing onto the same spelling (discriminating negative).
#[test]
fn dirty_premise_preflight_matches_root_relative_rules_under_a_subdirectory_root()
-> Result<(), String> {
    let (top, sub) = subdir_root_fixture("dirty-preflight-subdir")?;
    let result = (|| -> Result<(), String> {
        let head = crate::agent::artifact::current_git_head(&sub)?;
        let violations = conservative_dirty_premise_violations(&sub, &head, None, None)?;
        if violations != vec!["src/plain.rs".to_string(), "../src/plain.rs".to_string()] {
            return Err(format!(
                "expected the namesake outside the root and the root's file root-relative, never the operational file: {violations:?}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&top);
    result
}

/// #13947: a user's `diff.relative=true` must not change which dirty paths
/// the preflight names or how they are spelled under a subdirectory root.
#[test]
fn dirty_premise_preflight_ignores_a_diff_relative_setting_under_a_subdirectory_root()
-> Result<(), String> {
    let (top, sub) = subdir_root_fixture("dirty-preflight-diff-relative")?;
    let result = (|| -> Result<(), String> {
        run_git(&top, &["config", "diff.relative", "true"])?;
        let head = crate::agent::artifact::current_git_head(&sub)?;
        let violations = conservative_dirty_premise_violations(&sub, &head, None, None)?;
        if violations != vec!["src/plain.rs".to_string(), "../src/plain.rs".to_string()] {
            return Err(format!(
                "diff.relative must not change the inventory: {violations:?}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&top);
    result
}

/// #13947: the exact check admits the confined target only for the root's
/// own file. The repository-level namesake `src/plain.rs` is refused even
/// though the packet allows the root-relative `src/plain.rs`.
#[test]
fn trusted_surface_does_not_admit_a_repository_level_namesake_under_a_subdirectory_root()
-> Result<(), String> {
    let (top, sub) = subdir_root_fixture("trusted-surface-subdir")?;
    let result = (|| -> Result<(), String> {
        let packet = serde_json::json!({
            "seam_id": "seam:sample",
            "allowed_edit_surface": ["src/plain.rs"],
            "forbidden_files": []
        });
        let policy = edit_cage_policy_from_packet(
            &serde_json::to_string(&packet).map_err(|error| error.to_string())?,
            "seam:sample",
        )?;
        let head = crate::agent::artifact::current_git_head(&sub)?;
        let violations = trusted_head_surface_violations(&sub, &policy, &[], &head)?;
        if violations != vec!["../src/plain.rs".to_string()] {
            return Err(format!(
                "only the repository-level namesake may violate: {violations:?}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&top);
    result
}

/// The terminal receipt-refusal authority records the narration beside a
/// committed after verdict (#5262 review): the late trusted-surface
/// refusal fires only after `finish_repair_attempt`, so the resumable
/// authority refuses it by design and the recovery route would otherwise
/// never reach `agent status`. Pins that the record lands, that state and
/// the after verdict are untouched, and that the resumable authority
/// stays guarded for this attempt.
#[test]
fn terminal_receipt_refusal_records_beside_the_after_verdict() -> Result<(), String> {
    let root = test_repo_root("terminal-receipt-refusal")?;
    let result = (|| -> Result<(), String> {
        let prepared = prepare_sample_attempt(&root, "seam:sample", "a")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let attempt_id = &finished.repair_attempt_id;
        let reason = "repair receipt observed repository path outside trusted edit surface: src.rs. to recover: commit the production change, then start a new attempt.";

        record_repair_attempt_terminal_receipt_refusal_from(&root, None, attempt_id, reason)?;
        let manifest = load_repair_attempt_manifest(&root, attempt_id)?;
        let refusal = manifest.last_after_refusal.as_ref().ok_or_else(|| {
            "the terminal receipt refusal was not recorded on the manifest".to_string()
        })?;
        if !refusal.reason.contains("to recover:") {
            return Err(format!(
                "recorded refusal lost the recovery route: {refusal:?}"
            ));
        }
        if manifest.after.is_none() || manifest.state != RepairAttemptState::ReadyToFinish {
            return Err(format!(
                "the terminal record moved the attempt's finish: state {:?}, after present {}",
                manifest.state,
                manifest.after.is_some()
            ));
        }

        // The resumable authority stays guarded beside the committed
        // verdict: only the trusted-surface family routes to the terminal
        // writer.
        match record_repair_attempt_after_refusal_from(&root, None, attempt_id, "resumable") {
            Err(error) if error.contains("already has an after verdict") => {}
            other => {
                return Err(format!(
                    "resumable refusal authority must stay guarded: {other:?}"
                ));
            }
        }
        // The terminal authority refuses an attempt that never finished:
        // its observation belongs to the resumable authority.
        run_git(&root, &["checkout", "--", "tests/target.rs"])?;
        let awaiting = prepare_sample_attempt(&root, "seam:sample", "b")?;
        match record_repair_attempt_terminal_receipt_refusal_from(
            &root,
            None,
            &awaiting.manifest.repair_attempt_id,
            reason,
        ) {
            Err(error) if error.contains("no after verdict") => {}
            other => {
                return Err(format!(
                    "terminal authority must refuse an attempt without a verdict: {other:?}"
                ));
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The terminal after-phase authority (#7378) shares the receipt
/// authority's locked write: a cage-violation narration recorded after
/// the durable finish lands beside the verdict, keeps state and verdict
/// byte-preserved, and refuses an attempt that never finished.
#[test]
fn terminal_after_refusal_records_beside_the_verdict() -> Result<(), String> {
    let root = test_repo_root("terminal-after-refusal")?;
    let result = (|| -> Result<(), String> {
        let prepared = prepare_sample_attempt(&root, "seam:sample", "a")?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        let attempt_id = &finished.repair_attempt_id;
        let reason = "edit-cage verdict for the attempt: Violated; the edit cage refused 1 path(s): src/lib.rs (ForbiddenPath). To recover: undo the refused changes, then start a new attempt.";

        record_repair_attempt_terminal_after_refusal_from(&root, None, attempt_id, reason)?;
        let manifest = load_repair_attempt_manifest(&root, attempt_id)?;
        let refusal = manifest.last_after_refusal.as_ref().ok_or_else(|| {
            "the terminal after-phase refusal was not recorded on the manifest".to_string()
        })?;
        if !refusal.reason.contains("ForbiddenPath") {
            return Err(format!("recorded refusal lost the cage cause: {refusal:?}"));
        }
        if manifest.after.is_none() || manifest.state != RepairAttemptState::ReadyToFinish {
            return Err(format!(
                "the terminal record moved the attempt's finish: state {:?}, after present {}",
                manifest.state,
                manifest.after.is_some()
            ));
        }

        // The terminal authority refuses an attempt that never finished:
        // its observation belongs to the resumable authority.
        run_git(&root, &["checkout", "--", "tests/target.rs"])?;
        let awaiting = prepare_sample_attempt(&root, "seam:sample", "b")?;
        match record_repair_attempt_terminal_after_refusal_from(
            &root,
            None,
            &awaiting.manifest.repair_attempt_id,
            reason,
        ) {
            Err(error) if error.contains("no after verdict") => {}
            other => {
                return Err(format!(
                    "terminal authority must refuse an attempt without a verdict: {other:?}"
                ));
            }
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn strict_git_paths_inventory_rejects_non_utf8() -> Result<(), String> {
    // The strict-failure side of the NUL authority at the repair-attempt
    // decode boundary: non-UTF-8 records fail loudly instead of
    // collapsing through lossy conversion (which would admit a rewritten
    // path in the trusted-surface validator).
    let err = match decode_git_paths(b"ok.txt\0\xffbad\0", "diff --name-only -z") {
        Err(err) => err,
        Ok(paths) => {
            return Err(format!("non-UTF-8 inventory must fail, decoded {paths:?}"));
        }
    };
    if !err.contains("not valid UTF-8") {
        return Err(format!("unexpected strict-decode error: {err}"));
    }
    Ok(())
}

#[test]
fn git_paths_decode_exotic_names_exact() -> Result<(), String> {
    // No-regression pin for the #4006 strict-decode migration: this
    // route already passed `-z`, so space and non-ASCII names decoded
    // before and must decode after. The migration's behavior delta is
    // strictness (non-UTF-8/empty records fail instead of collapsing),
    // pinned by `strict_git_paths_inventory_rejects_non_utf8`; live
    // non-UTF-8 names are impractical on Windows runners. Asserts
    // through the real `git_paths` production path.
    let root = test_repo_root("nul-paths")?;
    let result = (|| -> Result<(), String> {
        std::fs::write(root.join("sp ace.txt"), "spaces\n")
            .map_err(|error| format!("write fixture failed: {error}"))?;
        std::fs::write(root.join("uni-\u{e9}.txt"), "unicode\n")
            .map_err(|error| format!("write fixture failed: {error}"))?;
        run_git(&root, &["add", "-A"])?;
        run_git(&root, &["commit", "--no-gpg-sign", "-qm", "exotic"])?;
        let mut paths = git_paths(&root, &["diff", "--name-only", "-z", "HEAD~1", "HEAD"])?;
        paths.sort();
        let expected = vec!["sp ace.txt".to_string(), "uni-\u{e9}.txt".to_string()];
        if paths != expected {
            return Err(format!(
                "exotic path inventory mismatch: got {paths:?}, want {expected:?}"
            ));
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn git_paths_spawns_through_the_shared_git_authority() -> Result<(), String> {
    // #4363: the trusted-surface inventory must spawn through the shared
    // `crate::git` deadline/process-owner authority, not a direct git
    // process construction. A missing root fails the spawn inside the
    // shared collector, and the collector's describe text (`git -C <root>
    // ...`) is produced only on that shared path — a direct spawn can
    // never emit it, so its presence discriminates the routing. The
    // caller's own `run git ... failed` wrapper must survive so the
    // fail-closed admission error family is unchanged. The deadline
    // plumbing is established adapter-level by
    // `git_paths_supplies_the_promised_bounded_deadline`; the
    // terminate-and-reap behavior with a named timeout error is owned
    // by `git.rs`'s re-exec harness tests.
    let missing = Path::new("definitely-missing-git-root-for-4363");
    let Err(error) = git_paths(
        missing,
        &["ls-files", "--others", "--exclude-standard", "-z"],
    ) else {
        return Err(
            "an inventory against a missing root must fail closed, not succeed".to_string(),
        );
    };
    if !error.starts_with("run git ") {
        return Err(format!(
            "expected the caller wrapper to survive, got: {error}"
        ));
    }
    if !error.contains("git -C") {
        return Err(format!(
            "expected the shared authority's describe text (git -C), got: {error}"
        ));
    }
    if !error.contains("failed to run") {
        return Err(format!(
            "expected the shared spawn-failure family text, got: {error}"
        ));
    }
    Ok(())
}

#[test]
fn git_paths_supplies_the_promised_bounded_deadline() -> Result<(), String> {
    // #4363 review: the routing witness above proves git_paths spawns
    // through the shared authority, but not that it supplies a bounded
    // deadline — a `None` (unbounded) argument would pass it. A zero
    // injected deadline through the same production wrapper path is
    // rejected by the shared authority BEFORE any spawn with the named
    // timeout-family error, so this case fails deterministically (no
    // git execution, no hung fixture) unless the deadline reaches the
    // shared authority. The production wrapper binds the fixed
    // `GIT_PATHS_DEADLINE` ceiling by construction; this test pins the
    // ceiling as nonzero and proves the plumbing honors a supplied
    // bound.
    if GIT_PATHS_DEADLINE.is_zero() {
        return Err("the trusted-surface deadline must be positive".to_string());
    }
    let plain_dir = std::env::temp_dir().join(format!(
        "ripr-git-paths-deadline-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0)
    ));
    std::fs::create_dir_all(&plain_dir).map_err(|err| format!("create plain root: {err}"))?;
    let result = git_paths_with_deadline(
        &plain_dir,
        &["ls-files", "--others", "--exclude-standard", "-z"],
        Some(Duration::ZERO),
    );
    std::fs::remove_dir_all(&plain_dir).map_err(|err| format!("remove plain root: {err}"))?;
    let Err(error) = result else {
        return Err("a zero injected deadline must fail closed, not succeed".to_string());
    };
    if !error.starts_with("run git ") {
        return Err(format!(
            "expected the caller wrapper to survive, got: {error}"
        ));
    }
    if !error.contains(crate::git::GIT_INVOCATION_TIMEOUT_PREFIX) {
        return Err(format!(
            "expected the shared timeout family for the injected deadline, got: {error}"
        ));
    }
    if !error.contains("zero deadline") {
        return Err(format!(
            "expected the shared zero-deadline rejection (no spawn), got: {error}"
        ));
    }
    Ok(())
}

#[test]
fn restore_returns_a_finished_attempt_to_retryable_awaiting_edit() -> Result<(), String> {
    let root = test_repo_root("restore")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "restore")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;

    // Finish without the focused edit: a terminal after state the apply
    // path can no longer retry through.
    finish_repair_attempt(
        &root,
        &attempt_id,
        &resolved.packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let (_, _, finished) = open_attempt(&root, None, &attempt_id)?;
    if finished.state == RepairAttemptState::AwaitingEdit || finished.after.is_none() {
        return Err(format!(
            "the sample attempt did not finish into a terminal state: {:?}",
            finished.state
        ));
    }

    // Restoring returns the exact before state, so the identical retry
    // resolves the attempt again.
    restore_repair_attempt_to_awaiting_edit(&root, &attempt_id)?;
    let (_, _, restored) = open_attempt(&root, None, &attempt_id)?;
    if restored.state != RepairAttemptState::AwaitingEdit || restored.after.is_some() {
        return Err(format!(
            "the restored attempt is not awaiting_edit without an after block: {:?}",
            restored.state
        ));
    }
    resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;

    // Restoring an already-awaiting attempt is a typed refusal.
    let again = restore_repair_attempt_to_awaiting_edit(&root, &attempt_id);
    match again {
        Err(error) if error.contains("already awaiting_edit") => {}
        other => {
            return Err(format!(
                "restoring an awaiting attempt was not refused: {other:?}"
            ));
        }
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// Two after phases racing the same attempt must not both report success
/// with a silent lost update: exactly one commits, the loser gets a typed
/// refusal (contention or already-ended), and the manifest matches the
/// winner's verdict (#5287).
///
/// A race that ends in an infrastructure error (a transient file or
/// process failure under parallel load, never a typed refusal) retries
/// with a fresh attempt: only a clean double-success fails fast, so the
/// lost-update signal stays loud while Windows rename flakes stay quiet.
#[test]
fn concurrent_finish_attempts_leave_exactly_one_winner() -> Result<(), String> {
    let mut last_infrastructure_error = String::new();
    for round in 0..3 {
        let label = format!("concurrent-finish-{round}");
        // Setup/teardown IO failures (fixture git, temp dirs) are
        // infrastructure too: a real product bug still fails, either as a
        // lost update, a wrong refusal, or three exhausted rounds.
        let outcome = match race_two_finishes(&label) {
            Ok(outcome) => outcome,
            Err(error) => RaceOutcome::Infrastructure(error),
        };
        match outcome {
            RaceOutcome::Clean => return Ok(()),
            RaceOutcome::LostUpdate => {
                return Err(
                    "both concurrent after phases reported success; one verdict was silently lost"
                        .to_string(),
                );
            }
            RaceOutcome::Infrastructure(error) => {
                last_infrastructure_error = error;
            }
            RaceOutcome::WrongRefusal(error) => return Err(error),
        }
    }
    Err(format!(
        "the race kept hitting infrastructure errors: {last_infrastructure_error}"
    ))
}

enum RaceOutcome {
    Clean,
    LostUpdate,
    Infrastructure(String),
    WrongRefusal(String),
}

fn race_two_finishes(label: &str) -> Result<RaceOutcome, String> {
    let root = test_repo_root(label)?;
    let outcome = race_two_finishes_at(&root, label)?;
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(outcome)
}

fn race_two_finishes_at(root: &Path, label: &str) -> Result<RaceOutcome, String> {
    let prepared = prepare_sample_attempt(root, "seam:sample", label)?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let packet = root.join(&find_manifest_artifact(&prepared.manifest, "agent_packet")?.path);
    let test_path = root.join("tests/target.rs");
    std::fs::create_dir_all(
        test_path
            .parent()
            .ok_or_else(|| "test path has no parent".to_string())?,
    )
    .map_err(|error| format!("create tests dir failed: {error}"))?;
    std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
        .map_err(|error| format!("write {} failed: {error}", test_path.display()))?;

    let barrier = std::sync::Arc::new(std::sync::Barrier::new(2));
    let run_finish = |barrier: std::sync::Arc<std::sync::Barrier>| {
        let root = root.to_path_buf();
        let attempt_id = attempt_id.clone();
        let packet = packet.clone();
        std::thread::spawn(move || {
            barrier.wait();
            finish_repair_attempt(
                &root,
                &attempt_id,
                &packet,
                HeadMovement::AdmitDescendantCommits,
            )
        })
    };
    let first = run_finish(std::sync::Arc::clone(&barrier));
    let second = run_finish(barrier);
    let first = first
        .join()
        .map_err(|payload| format!("first finish thread panicked: {payload:?}"))?;
    let second = second
        .join()
        .map_err(|payload| format!("second finish thread panicked: {payload:?}"))?;

    let (winner, loser) = match (first, second) {
        (Ok(after), Err(error)) | (Err(error), Ok(after)) => (after, error),
        (Ok(_), Ok(_)) => return Ok(RaceOutcome::LostUpdate),
        (Err(first), Err(second)) => {
            return Ok(RaceOutcome::Infrastructure(format!(
                "both concurrent after phases failed: {first:?} / {second:?}"
            )));
        }
    };
    if loser.contains("failed:") {
        return Ok(RaceOutcome::Infrastructure(format!(
            "the losing after phase hit an infrastructure error: {loser:?}"
        )));
    }
    if !loser.contains("another process") && !loser.contains("already ") {
        return Ok(RaceOutcome::WrongRefusal(format!(
            "the losing after phase was not refused as contention or already-ended: {loser:?}"
        )));
    }
    let finished = load_repair_attempt_manifest(root, &attempt_id)?;
    if finished.after.as_ref() != Some(&winner) {
        return Ok(RaceOutcome::WrongRefusal(format!(
            "the manifest verdict does not match the winning after phase: {:?}",
            finished.after
        )));
    }
    Ok(RaceOutcome::Clean)
}

/// A commit attempted while another holder owns the attempt lock is
/// refused as contention without touching the manifest (#5287).
/// The lock is opened for writing inside the repository's `target/`, so a link
/// planted at its name must not create or open the file it points at.
#[cfg(unix)]
#[test]
fn manifest_commit_lock_does_not_follow_a_link() -> Result<(), String> {
    let root = test_repo_root("commit-lock-link")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "commit-lock-link")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let (_store, manifest_path, _manifest) = open_attempt(&root, None, &attempt_id)?;
    let attempt_dir = manifest_path
        .parent()
        .ok_or_else(|| "manifest path has no parent".to_string())?;
    let outside = root.join("linked-elsewhere");
    let link = attempt_dir.join(super::REPAIR_ATTEMPT_COMMIT_LOCK);
    std::os::unix::fs::symlink(&outside, &link)
        .map_err(|error| format!("link {} failed: {error}", link.display()))?;
    let refused = lock_manifest_for_commit(attempt_dir, &attempt_id).is_err();
    let created = outside.exists();
    std::fs::remove_file(&link)
        .map_err(|error| format!("remove {} failed: {error}", link.display()))?;
    let regular = lock_manifest_for_commit(attempt_dir, &attempt_id).map(|_| ());
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    if !refused || created {
        return Err(format!(
            "lock through a link: refused {refused}, target created {created}"
        ));
    }
    regular
}

#[test]
fn manifest_commit_under_a_held_lock_is_refused_as_contention() -> Result<(), String> {
    let root = test_repo_root("commit-contention")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "commit-contention")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let (_store, manifest_path, _manifest) = open_attempt(&root, None, &attempt_id)?;
    let attempt_dir = manifest_path
        .parent()
        .ok_or_else(|| "manifest path has no parent".to_string())?;
    let base_bytes = std::fs::read(&manifest_path)
        .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;

    let _held = lock_manifest_for_commit(attempt_dir, &attempt_id)?;
    let refused = commit_manifest_locked(
        &manifest_path,
        &attempt_id,
        &base_bytes,
        &base_bytes,
        |_| Ok(()),
    );
    match refused {
        Err(error) if error.contains("being finished by another process") => {}
        other => {
            return Err(format!(
                "a commit under a held lock was not refused as contention: {other:?}"
            ));
        }
    }
    let untouched = std::fs::read(&manifest_path)
        .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
    if untouched != base_bytes {
        return Err("a refused commit changed the manifest bytes".to_string());
    }
    drop(_held);
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// A rejected state check must preserve bytes and release the commit lock,
/// so a later after-phase observation and finish can still commit.
#[test]
fn rejected_manifest_commit_releases_lock_for_retry() -> Result<(), String> {
    let root = test_repo_root("commit-check-retry")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "commit-check-retry")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let (_, manifest_path, base_bytes, _) = open_attempt_with_bytes(&root, None, &attempt_id)?;
    let rejected = commit_manifest_locked(
        &manifest_path,
        &attempt_id,
        &base_bytes,
        b"must never replace the manifest",
        |_| Err("injected state-check refusal".to_string()),
    );
    if rejected != Err("injected state-check refusal".to_string()) {
        return Err(format!("state check did not refuse: {rejected:?}"));
    }
    let untouched = std::fs::read(&manifest_path)
        .map_err(|error| format!("read manifest after refusal: {error}"))?;
    if untouched != base_bytes {
        return Err("rejected state check changed the manifest".to_string());
    }
    record_repair_attempt_after_refusal(&root, &attempt_id, "retry observation")?;
    let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
    finish_repair_attempt(
        &root,
        &attempt_id,
        &resolved.packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let (_, _, finished) = open_attempt(&root, None, &attempt_id)?;
    if finished.state == RepairAttemptState::AwaitingEdit
        || finished.after.is_none()
        || finished.last_after_refusal.is_some()
    {
        return Err(format!(
            "retry did not finish and clear refusal: {finished:?}"
        ));
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// A read error after acquiring the commit lock must preserve prior evidence
/// and remain operational, even when its path contains retry-refusal text.
#[test]
fn manifest_read_failure_preserves_evidence_without_retry_classification() -> Result<(), String> {
    let root = test_repo_root(REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL)?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "read-failure")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let (_, manifest_path, base_bytes, _) = open_attempt_with_bytes(&root, None, &attempt_id)?;
    let attempt_dir = manifest_path
        .parent()
        .ok_or_else(|| "manifest path has no parent".to_string())?;
    let backup = attempt_dir.join("interrupted-manifest.json");
    let evidence = prepared
        .manifest
        .artifacts
        .iter()
        .map(|artifact| {
            let path = root.join(&artifact.path);
            std::fs::read(&path)
                .map(|bytes| (path.clone(), bytes))
                .map_err(|error| format!("capture {} failed: {error}", path.display()))
        })
        .collect::<Result<Vec<_>, _>>()?;
    if evidence.len() != 3 {
        return Err(format!(
            "expected three captured artifacts, got {}",
            evidence.len()
        ));
    }

    // Preserve the real manifest, then make its leaf unreadable as bytes.
    // Unlike permission bits, reading a directory fails on Unix and Windows.
    std::fs::rename(&manifest_path, &backup)
        .map_err(|error| format!("backup manifest failed: {error}"))?;
    std::fs::create_dir(&manifest_path)
        .map_err(|error| format!("inject manifest read failure: {error}"))?;
    let checked = std::cell::Cell::new(false);
    let result = commit_manifest_locked(
        &manifest_path,
        &attempt_id,
        &base_bytes,
        b"must never replace the manifest",
        |_| {
            checked.set(true);
            Ok(())
        },
    );
    let error = result
        .err()
        .ok_or_else(|| "manifest read unexpectedly succeeded".to_string())?;
    if !error.starts_with(&format!("read {} failed:", manifest_path.display()))
        || !error.contains(REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL)
    {
        return Err(format!("did not reach the intended read failure: {error}"));
    }
    if repair_attempt_commit_error_is_retry_refusal(&error) {
        return Err(format!("operational read error became retryable: {error}"));
    }
    if checked.get()
        || !manifest_path.is_dir()
        || std::fs::read(&backup).map_err(|e| e.to_string())? != base_bytes
    {
        return Err(
            "read failure ran the state check, replaced the destination, or changed the backup"
                .to_string(),
        );
    }
    let released = lock_manifest_for_commit(attempt_dir, &attempt_id)?;
    drop(released);
    for (path, bytes) in &evidence {
        if std::fs::read(path).map_err(|error| error.to_string())? != *bytes {
            return Err(format!(
                "read failure changed captured evidence: {}",
                path.display()
            ));
        }
    }

    // Recovery is explicit: no finish or state transition happened on error.
    std::fs::remove_dir(&manifest_path).map_err(|error| error.to_string())?;
    std::fs::rename(&backup, &manifest_path).map_err(|error| error.to_string())?;
    let (_, _, resumed) = open_attempt(&root, None, &attempt_id)?;
    if resumed.state != RepairAttemptState::AwaitingEdit
        || resumed.after.is_some()
        || resumed.last_after_refusal.is_some()
    {
        return Err(format!("read failure advanced the attempt: {resumed:?}"));
    }
    let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
    finish_repair_attempt(
        &root,
        &attempt_id,
        &resolved.packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let (_, _, finished) = open_attempt(&root, None, &attempt_id)?;
    if finished.state == RepairAttemptState::AwaitingEdit || finished.after.is_none() {
        return Err("explicit recovery did not finish the attempt".to_string());
    }
    let terminal_bytes = std::fs::read(&manifest_path).map_err(|error| error.to_string())?;
    match finish_repair_attempt(
        &root,
        &attempt_id,
        &resolved.packet_path,
        HeadMovement::AdmitDescendantCommits,
    ) {
        Err(error) if error.contains("already ") => {}
        other => return Err(format!("finished attempt was not refused: {other:?}")),
    }
    if std::fs::read(&manifest_path).map_err(|error| error.to_string())? != terminal_bytes {
        return Err("repeated finish changed the terminal manifest".to_string());
    }
    for (path, bytes) in &evidence {
        if std::fs::read(path).map_err(|error| error.to_string())? != *bytes {
            return Err(format!(
                "recovery changed captured evidence: {}",
                path.display()
            ));
        }
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// A commit whose base predates a concurrent manifest change is refused
/// without overwriting the newer bytes (#5287).
#[test]
fn manifest_commit_on_a_stale_base_is_refused_without_overwriting() -> Result<(), String> {
    let root = test_repo_root("commit-stale-base")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "commit-stale-base")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let (_store, manifest_path, _manifest) = open_attempt(&root, None, &attempt_id)?;
    let base_bytes = std::fs::read(&manifest_path)
        .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;

    // A concurrent writer moves the manifest (a refusal keeps the state,
    // so only the byte comparison can catch it).
    record_repair_attempt_after_refusal(&root, &attempt_id, "concurrent refusal")?;
    let committed = commit_manifest_locked(
        &manifest_path,
        &attempt_id,
        &base_bytes,
        &base_bytes,
        |_| Ok(()),
    );
    match committed {
        Err(error) if error.contains("changed while the after phase ran") => {}
        other => {
            return Err(format!(
                "a commit on a stale base was not refused: {other:?}"
            ));
        }
    }
    let (_, _, current) = open_attempt(&root, None, &attempt_id)?;
    if current.last_after_refusal.is_none() {
        return Err("a refused stale commit clobbered the concurrent refusal".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// The committing opener returns the exact bytes its manifest was
/// decoded from: base and parse are one snapshot, so no concurrent
/// commit can slip between them (#5406 review).
#[test]
fn open_attempt_with_bytes_returns_its_decoded_snapshot() -> Result<(), String> {
    let root = test_repo_root("snapshot-round-trip")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "snapshot-round-trip")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let (_, manifest_path, base_bytes, manifest) =
        open_attempt_with_bytes(&root, None, &attempt_id)?;
    let decoded: RepairAttemptManifest = serde_json::from_slice(&base_bytes)
        .map_err(|error| format!("decode snapshot bytes failed: {error}"))?;
    if decoded.repair_attempt_id != manifest.repair_attempt_id || decoded.state != manifest.state {
        return Err("snapshot bytes do not decode to the opened manifest".to_string());
    }
    let on_disk = std::fs::read(&manifest_path)
        .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
    if on_disk != base_bytes {
        return Err("snapshot bytes do not match the manifest on disk".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// The retry-refusal classifier accepts exactly the two commit-refusal
/// sentences and rejects terminal, operational, and lookalike errors,
/// so only a genuinely retryable commit loss maps to exit 3.
#[test]
fn commit_retry_refusal_classifier_matches_only_retryable_losses() -> Result<(), String> {
    let id = "repair-attempt-0123456789abcdef01234567";
    let contention = format!("repair attempt {id} {REPAIR_ATTEMPT_CONTENTION_TAIL}");
    let underfoot = format!("repair attempt {id} {REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL}");
    for error in [&contention, &underfoot] {
        if !repair_attempt_commit_error_is_retry_refusal(error) {
            return Err(format!("retry refusal not classified: {error:?}"));
        }
    }
    for error in [
        format!("repair attempt {id} already finished; restore it for a retry"),
        "read attempt.json failed: Access is denied.".to_string(),
        "repair attempt is being finished".to_string(),
        String::new(),
    ] {
        if repair_attempt_commit_error_is_retry_refusal(&error) {
            return Err(format!("non-retry error misclassified: {error:?}"));
        }
    }
    Ok(())
}

#[test]
fn commit_retry_refusal_rejects_embedded_messages_and_invalid_ids() -> Result<(), String> {
    let id = "repair-attempt-0123456789abcdef01234567";
    for tail in [
        REPAIR_ATTEMPT_CONTENTION_TAIL,
        REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL,
    ] {
        let sentence = format!("repair attempt {id} {tail}");
        for error in [
            format!("read /tmp/{sentence}/attempt.json failed: Permission denied"),
            format!("open /tmp/{tail}/after.lock failed: Permission denied"),
            format!("{sentence}: Permission denied"),
            format!("{sentence}\n"),
            format!("repair attempt invalid {tail}"),
            format!("repair attempt repair-attempt-0123456789abcdef0123456g {tail}"),
        ] {
            if repair_attempt_commit_error_is_retry_refusal(&error) {
                return Err(format!(
                    "operational or malformed error became retryable: {error:?}"
                ));
            }
        }
    }
    Ok(())
}

/// A recorded after-phase refusal is an observation on the attempt: the
/// manifest still validates against its before commitment, the attempt
/// stays resumable, the reason is bounded, and the next after phase that
/// reaches the durable finish clears it.
#[test]
fn recorded_after_refusal_keeps_the_attempt_resumable_until_finish() -> Result<(), String> {
    let root = test_repo_root("refusal")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "refusal")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let (_, manifest_path, _) = open_attempt(&root, None, &attempt_id)?;
    let before_bytes = std::fs::read(&manifest_path)
        .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
    if String::from_utf8_lossy(&before_bytes).contains("last_after_refusal") {
        return Err("a manifest without a refusal must not carry the field".to_string());
    }

    let long_reason = format!("agent verify refused: {}", "x".repeat(10_000));
    record_repair_attempt_after_refusal(&root, &attempt_id, &long_reason)?;
    let (_, _, refused) = open_attempt(&root, None, &attempt_id)?;
    let refusal = refused
        .last_after_refusal
        .clone()
        .ok_or_else(|| "the refusal was not recorded".to_string())?;
    if refused.state != RepairAttemptState::AwaitingEdit || refused.after.is_some() {
        return Err(format!(
            "recording a refusal moved the attempt: {:?}",
            refused.state
        ));
    }
    if !refusal.reason.starts_with("agent verify refused: ")
        || !refusal.reason.ends_with(" [truncated]")
        || refusal.reason.len() > REPAIR_ATTEMPT_REFUSAL_MAX_BYTES + " [truncated]".len()
    {
        return Err(format!(
            "the refusal reason is not bounded: {} bytes",
            refusal.reason.len()
        ));
    }
    if refusal.repository_head.as_deref() != Some(refused.repository_head.as_str()) {
        return Err(format!(
            "the refusal did not record the current HEAD: {:?}",
            refusal.repository_head
        ));
    }
    // The inventory status reads sees the same refusal, and the after
    // phase can still select the attempt.
    let inventory = inventory_repair_attempts(&root)?;
    match inventory.as_slice() {
        [RepairAttemptInventoryEntry::Valid(manifest)]
            if manifest.last_after_refusal.as_ref() == Some(&refusal) => {}
        other => return Err(format!("inventory lost the refusal: {other:?}")),
    }
    let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;

    if record_repair_attempt_after_refusal(&root, &attempt_id, "  ").is_ok() {
        return Err("an empty refusal reason must be refused".to_string());
    }

    // The sample attempt is an ordinary (not trust-bound) attempt, so its
    // after phase admits commits on top of the prepared head.
    finish_repair_attempt(
        &root,
        &attempt_id,
        &resolved.packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let (_, _, finished) = open_attempt(&root, None, &attempt_id)?;
    if finished.last_after_refusal.is_some() {
        return Err("finish must clear the earlier refusal".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// A refusal recorded for an already-finished attempt is refused and
/// leaves the terminal manifest byte-identical: the after verdict
/// supersedes the refusal observation.
#[test]
fn after_refusal_on_a_finished_attempt_is_refused_without_touching_the_manifest()
-> Result<(), String> {
    let root = test_repo_root("refusal-finished")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "refusal-finished")?;
    let attempt_id = prepared.manifest.repair_attempt_id.clone();
    let resolved = resolve_awaiting_repair_attempt(&root, Some(attempt_id.as_str()), None)?;
    finish_repair_attempt(
        &root,
        &attempt_id,
        &resolved.packet_path,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let (_, manifest_path, _) = open_attempt(&root, None, &attempt_id)?;
    let finished_bytes = std::fs::read(&manifest_path)
        .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
    match record_repair_attempt_after_refusal(&root, &attempt_id, "late refusal") {
        Err(error) if error.contains("already has an after verdict") => {}
        Err(error) => return Err(format!("unexpected refusal error: {error:?}")),
        Ok(()) => return Err("a refusal landed on a finished attempt".to_string()),
    }
    let kept_bytes = std::fs::read(&manifest_path)
        .map_err(|error| format!("read {} failed: {error}", manifest_path.display()))?;
    if kept_bytes != finished_bytes {
        return Err("the refused write still touched the terminal manifest".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// One head rule for the after phase and `ripr agent status`: an
/// ordinary attempt is current at its prepared head and at a commit on
/// top of it, and refused (still awaiting the edit) once history is
/// rewritten; a trust-bound attempt is current only at the exact
/// prepared head and otherwise finishes stale.
#[test]
fn after_phase_head_admission_follows_the_attempt_lineage() -> Result<(), String> {
    let root = test_repo_root("head-admission")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "admission")?;
    let manifest = prepared.manifest;
    let current = || AfterPhaseHeadAdmission::Current {
        movement: HeadMovement::AdmitDescendantCommits,
    };
    if after_phase_head_admission(&root, &manifest)? != current() {
        return Err("an ordinary attempt at its prepared head is current".to_string());
    }
    let mut trust_bound = manifest.clone();
    trust_bound.artifacts.push(RepairAttemptArtifact {
        role: crate::app::python_repair_binding::BINDING_ARTIFACT_ROLE.to_string(),
        path: "unused".to_string(),
        sha256: "unused".to_string(),
        bytes: 0,
    });
    if after_phase_head_admission(&root, &trust_bound)?
        != (AfterPhaseHeadAdmission::Current {
            movement: HeadMovement::RequireBaselineHead,
        })
    {
        return Err("a trust-bound attempt at its prepared head is current".to_string());
    }

    run_git(
        &root,
        &[
            "commit",
            "--no-gpg-sign",
            "--allow-empty",
            "-qm",
            "focused test",
        ],
    )?;
    let descendant = crate::agent::artifact::current_git_head(&root)?;
    if after_phase_head_admission(&root, &manifest)? != current() {
        return Err("an ordinary attempt admits a descendant commit".to_string());
    }
    if after_phase_head_admission(&root, &trust_bound)?
        != (AfterPhaseHeadAdmission::FinishesStale {
            current_head: descendant,
        })
    {
        return Err("a trust-bound attempt pins the exact prepared head".to_string());
    }

    // Rewrite the prepared commit itself (as `git commit --amend` right
    // after the before phase would).
    run_git(&root, &["reset", "-q", "--soft", &manifest.repository_head])?;
    run_git(
        &root,
        &[
            "commit",
            "--no-gpg-sign",
            "--amend",
            "--allow-empty",
            "-qm",
            "rewritten",
        ],
    )?;
    let rewritten = crate::agent::artifact::current_git_head(&root)?;
    match after_phase_head_admission(&root, &manifest)? {
        AfterPhaseHeadAdmission::RefusedDiverged { current_head } if current_head == rewritten => {}
        other => return Err(format!("rewritten history must refuse: {other:?}")),
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #9501 negative experiment: `status` read currentness from HEAD alone, so
/// an uncommitted production edit after the finish still printed `current`
/// while `receipt` refused the same state. Both now share one binding.
#[test]
fn finished_attempt_currentness_follows_worktree_drift_like_the_receipt() -> Result<(), String> {
    let root = test_repo_root("worktree-drift-currentness")?;
    let result = (|| -> Result<(), String> {
        let prepared = prepare_sample_attempt(&root, "seam:sample", "drift")?;
        let unrelated = root.join("target/ripr/unrelated.txt");
        std::fs::write(&unrelated, "prior unrelated bytes\n").map_err(|error| error.to_string())?;
        let finished = finish_sample_attempt(&root, &prepared)?;
        if finished.state != RepairAttemptState::ReadyToFinish {
            return Err(format!("expected a finished attempt: {:?}", finished.state));
        }
        let head = crate::agent::artifact::current_git_head(&root)?;
        let reading = repair_attempt_head_reading(&root, &finished, Some(&head));
        if reading.currentness() != "current" {
            return Err(format!(
                "undrifted finished attempt must read current: {reading:?}"
            ));
        }

        std::fs::write(&unrelated, "different unrelated bytes\n")
            .map_err(|error| error.to_string())?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true) {
            return Err("changed unrelated operational path remained current".to_string());
        }
        std::fs::write(&unrelated, "prior unrelated bytes\n").map_err(|error| error.to_string())?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true) {
            return Err(
                "restored unrelated operational path did not recover currentness".to_string(),
            );
        }

        let mut legacy = finished.clone();
        if let Some(after) = legacy.after.as_mut() {
            after.delta_binding = None;
        }
        let legacy_reading = repair_attempt_head_reading(&root, &legacy, Some(&head));
        if legacy_reading.head_current.is_some() {
            return Err(format!(
                "legacy path-only binding must be unknown: {legacy_reading:?}"
            ));
        }
        let mut invalid = legacy.clone();
        if let Some(after) = invalid.after.as_mut() {
            after.delta_binding = Some("unknown-version".to_string());
        }
        if validate_manifest(&invalid).is_ok() {
            return Err("unknown delta binding version was accepted".to_string());
        }
        let manifest_bytes =
            std::fs::read(&prepared.manifest_path).map_err(|error| error.to_string())?;
        let mut legacy_json: serde_json::Value =
            serde_json::from_slice(&manifest_bytes).map_err(|error| error.to_string())?;
        legacy_json["after"]
            .as_object_mut()
            .ok_or("missing after")?
            .remove("delta_binding");
        let mut null_json = legacy_json.clone();
        null_json["after"]["delta_binding"] = serde_json::Value::Null;
        let null_manifest: RepairAttemptManifest =
            serde_json::from_value(null_json).map_err(|error| error.to_string())?;
        validate_manifest(&null_manifest)?;
        if repair_attempt_head_reading(&root, &null_manifest, Some(&head))
            .head_current
            .is_some()
        {
            return Err("null delta binding must remain unknown".to_string());
        }
        std::fs::write(
            &prepared.manifest_path,
            serde_json::to_vec(&legacy_json).map_err(|error| error.to_string())?,
        )
        .map_err(|error| error.to_string())?;
        let packet = root.join(&find_manifest_artifact(&finished, "agent_packet")?.path);
        let attempt = finished.repair_attempt_id.as_str();
        match receipt_binding_from(&root, None, "seam:sample", &packet, Some(attempt)) {
            Err(error)
                if error
                    .message()
                    .contains("no post-change path identity binding") => {}
            other => return Err(format!("legacy receipt must be unavailable: {other:?}")),
        }
        std::fs::write(&prepared.manifest_path, manifest_bytes)
            .map_err(|error| error.to_string())?;

        // The selected path already appears in the finished delta. A
        // second edit keeps its kind (Modified) but changes its identity.
        let selected = root.join("tests/target.rs");
        let original = std::fs::read(&selected).map_err(|error| error.to_string())?;
        std::fs::write(&selected, b"#[test]\nfn focused() { assert!(false); }\n")
            .map_err(|error| error.to_string())?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true) {
            return Err("second edit to bound selected path remained current".to_string());
        }
        match receipt_binding_from(&root, None, "seam:sample", &packet, Some(attempt)) {
            Err(error) if error.message().contains("tampered or stale") => {}
            other => return Err(format!("receipt must refuse changed test bytes: {other:?}")),
        }
        std::fs::write(&selected, original).map_err(|error| error.to_string())?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true) {
            return Err("restored selected path did not recover currentness".to_string());
        }

        run_git(&root, &["add", "tests/target.rs"])?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true) {
            return Err("staging the selected path remained current".to_string());
        }
        run_git(&root, &["reset", "-q", "HEAD", "--", "tests/target.rs"])?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true) {
            return Err("restoring the index did not recover currentness".to_string());
        }
        let selected_bytes = std::fs::read(&selected).map_err(|error| error.to_string())?;
        std::fs::remove_file(&selected).map_err(|error| error.to_string())?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true) {
            return Err("deleting the selected path remained current".to_string());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink("../README.md", &selected)
                .map_err(|error| error.to_string())?;
            if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true)
            {
                return Err(
                    "replacing the selected path with a symlink remained current".to_string(),
                );
            }
            std::fs::remove_file(&selected).map_err(|error| error.to_string())?;
        }
        std::fs::write(&selected, selected_bytes).map_err(|error| error.to_string())?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true) {
            return Err(
                "restoring the deleted selected path did not recover currentness".to_string(),
            );
        }

        // Drift: an uncommitted production edit outside the allowed
        // surface after the verdict was bound. HEAD does not move.
        let production = root.join("src.rs");
        std::fs::write(&production, "pub fn drifted() {}\n")
            .map_err(|error| format!("write {} failed: {error}", production.display()))?;
        if crate::agent::artifact::current_git_head(&root)? != head {
            return Err("the drift must not move HEAD".to_string());
        }
        let drifted = repair_attempt_head_reading(&root, &finished, Some(&head));
        if drifted.currentness() == "current" {
            return Err(format!(
                "a drifted worktree must not read current: {drifted:?}"
            ));
        }
        // The authority path refuses the same state, and issues the
        // receipt before the drift.
        match receipt_binding_from(&root, None, "seam:sample", &packet, Some(attempt)) {
            Err(error) if error.message().contains("tampered or stale") => {}
            other => return Err(format!("receipt must refuse drift: {other:?}")),
        }
        std::fs::remove_file(&production)
            .map_err(|error| format!("remove {} failed: {error}", production.display()))?;
        let restored = repair_attempt_head_reading(&root, &finished, Some(&head));
        if restored.currentness() != "current" {
            return Err(format!(
                "reverting the drift must restore current: {restored:?}"
            ));
        }
        receipt_binding_from(&root, None, "seam:sample", &packet, Some(attempt))
            .map_err(|error| error.message())?;
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

#[test]
fn ignored_selected_test_uses_content_identity_for_currentness() -> Result<(), String> {
    let root = test_repo_root("ignored-bound-test")?;
    let result = (|| -> Result<(), String> {
        std::fs::write(root.join(".gitignore"), "tests/target.py\n")
            .map_err(|error| error.to_string())?;
        run_git(&root, &["add", ".gitignore"])?;
        run_git(&root, &["commit", "-q", "-m", "ignore selected test"])?;
        // Rust external targets must already be committed; an ignored
        // Python test retains the path-only content-identity control.
        let prepared =
            prepare_sample_attempt_for_target(&root, "seam:sample", "ignored", "tests/target.py")?;
        std::fs::write(root.join("tests/target.py"), "def test_focused(): pass\n")
            .map_err(|error| error.to_string())?;
        let packet = root.join(&find_manifest_artifact(&prepared.manifest, "agent_packet")?.path);
        finish_repair_attempt(
            &root,
            &prepared.manifest.repair_attempt_id,
            &packet,
            HeadMovement::AdmitDescendantCommits,
        )?;
        let finished = load_repair_attempt_manifest(&root, &prepared.manifest.repair_attempt_id)?;
        let head = crate::agent::artifact::current_git_head(&root)?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true) {
            return Err("ignored selected test was not initially current".to_string());
        }
        let selected = root.join("tests/target.py");
        let original = std::fs::read(&selected).map_err(|error| error.to_string())?;
        std::fs::write(&selected, b"def test_changed(): pass\n")
            .map_err(|error| error.to_string())?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current == Some(true) {
            return Err("changed ignored selected test remained current".to_string());
        }
        std::fs::write(&selected, original).map_err(|error| error.to_string())?;
        if repair_attempt_head_reading(&root, &finished, Some(&head)).head_current != Some(true) {
            return Err("restored ignored test did not recover currentness".to_string());
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The after-phase window decision observes the production currentness
/// predicate `finish_repair_attempt_from` calls, not just helper
/// equality (#5930, #6827 review): a `before` identity that predates an
/// A-B-A swap decides `current=false` even though the commit comparison
/// alone would pass. Movement cannot be injected mid-evaluation
/// deterministically, so the test brackets the decision with a stale
/// `before`, which is exactly what the call site passes after a
/// mid-window swap.
#[test]
fn after_phase_window_reports_an_a_b_a_swap_as_not_current() -> Result<(), String> {
    let root = test_repo_root("window-aba")?;
    let head = crate::agent::artifact::current_git_head(&root)?;
    let before = crate::agent::artifact::current_git_head_identity(&root)?;
    let (current, recorded) =
        after_phase_window_is_current(&root, &before, &head, HeadMovement::AdmitDescendantCommits)?;
    if !current {
        return Err("a quiet window at the manifest head must be current".to_string());
    }
    if recorded != head {
        return Err(format!(
            "the window must record the bracketing head, got {recorded}"
        ));
    }
    // A -> B -> A between the bracketing reads.
    run_git(
        &root,
        &[
            "commit",
            "--no-gpg-sign",
            "--allow-empty",
            "-qm",
            "interleaved",
        ],
    )?;
    run_git(&root, &["reset", "-q", "--soft", &head])?;
    if crate::agent::artifact::current_git_head(&root)? != head {
        return Err("the swap setup must return HEAD to the same commit".to_string());
    }
    let (moved, _) =
        after_phase_window_is_current(&root, &before, &head, HeadMovement::AdmitDescendantCommits)?;
    if moved {
        return Err("an A-B-A swap inside the window must not be current".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

fn prepare_sample_attempt(
    root: &Path,
    seam_id: &str,
    label: &str,
) -> Result<BeginRepairAttemptResult, String> {
    prepare_sample_attempt_for_target(root, seam_id, label, "tests/target.rs")
}

fn prepare_sample_attempt_for_target(
    root: &Path,
    seam_id: &str,
    label: &str,
    target: &str,
) -> Result<BeginRepairAttemptResult, String> {
    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow)
        .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
    let before = workflow.join(format!("before-{label}.json"));
    let packet = workflow.join(format!("packet-{label}.json"));
    let baseline = workflow.join(format!("baseline-{label}.json"));
    // Evidence-grade before snapshot, not an opaque blob: terminal-receipt
    // and retention tests bind verify documents to its validated content
    // digest, and every other consumer treats the bytes opaquely.
    let before_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root,
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            seam_id,
            "predicate_boundary",
            "src/lib.rs",
            1,
            "weakly_gripped",
        )]),
    )?;
    std::fs::write(&before, before_snapshot.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", before.display()))?;
    let packet_value = serde_json::json!({
        "seam_id": seam_id,
        "allowed_edit_surface": [target],
        "forbidden_files": []
    });
    let packet_text = serde_json::to_string_pretty(&packet_value)
        .map_err(|error| format!("serialize test packet failed: {error}"))?;
    std::fs::write(&packet, packet_text.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
    let policy = edit_cage_policy_from_packet(&packet_text, seam_id)?;
    write_edit_cage_baseline(root, &baseline, &policy)?;
    begin_repair_attempt_with(BeginRepairAttemptOptions {
        root,
        root_argument: root,
        seam_id,
        sources: &[
            BeforeArtifactSource {
                role: "before_snapshot",
                path: &before,
            },
            BeforeArtifactSource {
                role: "agent_packet",
                path: &packet,
            },
            BeforeArtifactSource {
                role: "edit_cage_baseline",
                path: &baseline,
            },
        ],
        expected_repository_head: None,
        next_command_suffix: None,
        store: None,
    })
}

fn test_repo_root(label: &str) -> Result<PathBuf, String> {
    let root = test_root(label)?;
    run_git(&root, &["init"])?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    run_git(&root, &["config", "user.name", "RIPR Test"])?;
    let readme = root.join("README.md");
    std::fs::write(&readme, "# test\n")
        .map_err(|error| format!("write {} failed: {error}", readme.display()))?;
    // The external Rust cage requires a committed selected target at
    // before-time. An empty Rust file is a clean insertion surface for
    // the lifecycle fixtures that add focused() after preparing an attempt.
    std::fs::create_dir_all(root.join("tests"))
        .map_err(|error| format!("create tests dir failed: {error}"))?;
    std::fs::write(root.join("tests/target.rs"), "")
        .map_err(|error| format!("write baseline target failed: {error}"))?;
    run_git(&root, &["add", "."])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])?;
    Ok(root)
}

fn finish_sample_attempt(
    root: &Path,
    prepared: &BeginRepairAttemptResult,
) -> Result<RepairAttemptManifest, String> {
    let test_path = root.join("tests/target.rs");
    std::fs::create_dir_all(
        test_path
            .parent()
            .ok_or_else(|| "test path has no parent".to_string())?,
    )
    .map_err(|error| format!("create tests dir failed: {error}"))?;
    std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
        .map_err(|error| format!("write {} failed: {error}", test_path.display()))?;
    let packet = root.join(&find_manifest_artifact(&prepared.manifest, "agent_packet")?.path);
    finish_repair_attempt(
        root,
        &prepared.manifest.repair_attempt_id,
        &packet,
        HeadMovement::AdmitDescendantCommits,
    )?;
    load_repair_attempt_manifest(root, &prepared.manifest.repair_attempt_id)
}

fn bound_receipt_bytes(manifest: &RepairAttemptManifest) -> Result<Vec<u8>, String> {
    bound_receipt_bytes_with_verify(manifest, None)
}

/// An attempt whose captured baseline already records `ambiguous: true`
/// is born unscorable: the manifest must say so in its limitations at
/// before-time (#7204), not exit 0 with the ambiguity living only in the
/// baseline artifact.
#[test]
fn ambiguous_baseline_attempt_discloses_the_ambiguity_in_its_manifest() -> Result<(), String> {
    let root = test_repo_root("ambiguous-baseline-disclosure")?;
    let result = (|| -> Result<(), String> {
        crate::testing::fixture_git::stage_case_collision_index_entries(&root)?;
        let prepared = prepare_sample_attempt(&root, "seam:sample", "ambiguous")?;
        // Control 1: the staged baseline really is the ambiguous one, so
        // the limitation below cannot drift from the artifact it cites.
        let baseline_artifact = find_manifest_artifact(&prepared.manifest, "edit_cage_baseline")?;
        let baseline_bytes = std::fs::read(root.join(&baseline_artifact.path))
            .map_err(|error| format!("read staged baseline failed: {error}"))?;
        // Control 2: the bytes this test decodes are the exact bytes the
        // manifest binds, so a capture-side artifact swap or rename
        // cannot bypass the disclosure without failing here.
        if u64::try_from(baseline_bytes.len()).map_err(|error| error.to_string())?
            != baseline_artifact.bytes
            || sha256_bytes(&baseline_bytes) != baseline_artifact.sha256
        {
            return Err(
                "the manifest's edit_cage_baseline binding does not match the staged bytes"
                    .to_string(),
            );
        }
        let baseline: serde_json::Value = serde_json::from_slice(&baseline_bytes)
            .map_err(|error| format!("decode staged baseline failed: {error}"))?;
        if baseline["ambiguous"] != serde_json::Value::Bool(true) {
            return Err(format!(
                "fixture baseline must record the ambiguity, got: {baseline}"
            ));
        }
        let joined = prepared.manifest.limitations.join("\n");
        if !joined.contains("ambiguous") {
            return Err(format!(
                "an attempt born with an ambiguous baseline must disclose it in the manifest limitations: {joined}"
            ));
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    result
}

/// #13216: decoding is a distinct requirement from digest binding. A
/// missing/nonboolean flag in bound bytes must remain unavailable, never
/// a legacy false default. The test rebinds only the reader's in-memory
/// artifact descriptor; it does not claim a tampered manifest validates.
#[test]
fn retained_baseline_reader_refuses_bound_malformed_ambiguity() -> Result<(), String> {
    let root = test_repo_root("baseline-reading-malformed")?;
    let result = (|| -> Result<(), String> {
        let prepared = prepare_sample_attempt(&root, "seam:sample", "reader")?;
        let original = prepared.manifest;
        assert_eq!(
            repair_attempt_baseline_reading(&root, &original),
            RepairAttemptBaselineReading::Unambiguous
        );
        let artifact = find_manifest_artifact(&original, "edit_cage_baseline")?;
        let path = root.join(&artifact.path);
        let bytes = std::fs::read(&path).map_err(|error| error.to_string())?;
        let baseline: serde_json::Value =
            serde_json::from_slice(&bytes).map_err(|error| error.to_string())?;
        for malformed in [None, Some(serde_json::json!("false"))] {
            let mut value = baseline.clone();
            let object = value
                .as_object_mut()
                .ok_or_else(|| "captured baseline is not an object".to_string())?;
            match malformed {
                Some(flag) => {
                    object.insert("ambiguous".to_string(), flag);
                }
                None => {
                    object.remove("ambiguous");
                }
            }
            let changed = serde_json::to_vec(&value).map_err(|error| error.to_string())?;
            std::fs::write(&path, &changed).map_err(|error| error.to_string())?;
            let mut rebound = original.clone();
            let descriptor = rebound
                .artifacts
                .iter_mut()
                .find(|entry| entry.role == "edit_cage_baseline")
                .ok_or_else(|| "fixture lost its baseline descriptor".to_string())?;
            descriptor.bytes = u64::try_from(changed.len()).map_err(|error| error.to_string())?;
            descriptor.sha256 = sha256_bytes(&changed);
            let reading = repair_attempt_baseline_reading(&root, &rebound);
            assert_eq!(reading.ambiguous(), None);
            assert!(!reading.permits_continuation());
            assert!(
                reading
                    .unavailable_reason()
                    .is_some_and(|reason| reason.contains("decode edit-cage baseline failed"))
            );
        }
        Ok(())
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// The disclosure is earned, not unconditional: a clean baseline keeps
/// the manifest's happy-path limitations exactly as before (#7204).
#[test]
fn clean_baseline_attempt_manifest_stays_without_an_ambiguity_disclosure() -> Result<(), String> {
    let root = test_repo_root("clean-baseline-disclosure")?;
    let result = (|| -> Result<(), String> {
        let prepared = prepare_sample_attempt(&root, "seam:sample", "clean")?;
        let ambiguous_limitation = prepared
            .manifest
            .limitations
            .iter()
            .find(|limitation| limitation.contains("ambiguous"));
        if let Some(limitation) = ambiguous_limitation {
            return Err(format!(
                "a clean baseline must not carry an ambiguity disclosure: {limitation}"
            ));
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    result
}

/// Retain a receipt/verify pair through the production path and return
/// the reloaded manifest.
fn retain_minted_pair(
    root: &Path,
    finished: &RepairAttemptManifest,
    receipt_bytes: &[u8],
    verify_bytes: &[u8],
) -> Result<RepairAttemptManifest, String> {
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let receipt_source = reports.join("agent-receipt.json");
    let verify_source = root.join("target/ripr/workflow/agent-verify.json");
    std::fs::write(&receipt_source, receipt_bytes)
        .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(&verify_source, verify_bytes)
        .map_err(|error| format!("write verify failed: {error}"))?;
    retain_terminal_evidence(
        root,
        &finished.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_source,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_source,
            },
        ],
    )?;
    load_repair_attempt_manifest(root, &finished.repair_attempt_id)
}

/// Rewrite one retained terminal artifact's bytes and rebind its manifest
/// entry (bytes + sha256), as a forgery that also holds the manifest
/// would. Returns the reloaded manifest.
fn rewrite_retained_terminal_artifact(
    root: &Path,
    manifest: &RepairAttemptManifest,
    role: &str,
    bytes: &[u8],
) -> Result<RepairAttemptManifest, String> {
    let artifact_path = root.join(
        &find_terminal_artifact_by_role(manifest, role)
            .ok_or_else(|| format!("retained pair has no {role}"))?
            .path,
    );
    std::fs::write(&artifact_path, bytes)
        .map_err(|error| format!("write forged {role} failed: {error}"))?;
    let manifest_path =
        repair_attempt_directory(root, &manifest.repair_attempt_id).join(REPAIR_ATTEMPT_MANIFEST);
    let manifest_raw = std::fs::read_to_string(&manifest_path)
        .map_err(|error| format!("read manifest failed: {error}"))?;
    let mut manifest_value: serde_json::Value = serde_json::from_str(&manifest_raw)
        .map_err(|error| format!("parse manifest failed: {error}"))?;
    let entry = manifest_value["terminal_artifacts"]
        .as_array_mut()
        .ok_or("manifest lost terminal_artifacts")?
        .iter_mut()
        .find(|artifact| artifact["role"] == role)
        .ok_or_else(|| format!("manifest lost its {role} entry"))?;
    entry["sha256"] = serde_json::Value::String(sha256_bytes(bytes));
    entry["bytes"] =
        serde_json::Value::from(u64::try_from(bytes.len()).map_err(|error| error.to_string())?);
    std::fs::write(
        &manifest_path,
        serde_json::to_vec_pretty(&manifest_value)
            .map_err(|error| format!("serialize rebound manifest failed: {error}"))?,
    )
    .map_err(|error| format!("write rebound manifest failed: {error}"))?;
    load_repair_attempt_manifest(root, &manifest.repair_attempt_id)
}

/// The CLI status disposition for one attempt, plus whether the
/// unconfirmed-receipt warning fired.
fn cli_disposition_for(root: &Path, attempt_id: &str) -> Result<(String, bool), String> {
    let report = crate::app::agent_status::build_agent_status_report_from(root, root, None);
    let attempt = report
        .repair_attempts
        .iter()
        .find(|attempt| attempt.attempt_id == attempt_id)
        .ok_or("status lost the attempt")?;
    let warned = report
        .warnings
        .iter()
        .any(|warning| warning.kind == "repair_receipt_unconfirmed");
    Ok((attempt.disposition.to_string(), warned))
}

fn bound_receipt_bytes_with_verify(
    manifest: &RepairAttemptManifest,
    verify_sha256: Option<&str>,
) -> Result<Vec<u8>, String> {
    let after = manifest
        .after
        .as_ref()
        .ok_or("finished sample has no after")?;
    let mut provenance = serde_json::json!({ "movement": "unchanged" });
    if let Some(sha256) = verify_sha256 {
        provenance["verify_artifact"] = serde_json::json!({
            "path": crate::agent::loop_commands::WORKFLOW_AGENT_VERIFY_ARTIFACT,
            "sha256": sha256
        });
    }
    let value = serde_json::json!({
        "status": "advisory",
        "provenance": provenance,
        "repair_attempt": {
            "attempt_id": after.attempt_id.as_str(),
            "after_head": after.repository_head,
            "delta_sha256": after.delta_sha256,
            "packet_sha256": after.packet_sha256
        }
    });
    serde_json::to_vec_pretty(&value)
        .map_err(|error| format!("serialize sample receipt failed: {error}"))
}

#[test]
fn terminal_retention_survives_a_later_compatibility_receipt() -> Result<(), String> {
    let root = test_repo_root("retain-terminal")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "a")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    let before_commitment = std::fs::read_to_string(
        repair_attempt_directory(&root, &finished.repair_attempt_id)
            .join(REPAIR_ATTEMPT_COMMITMENT),
    )
    .map_err(|error| format!("read before commitment failed: {error}"))?;

    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let receipt_path = reports.join("agent-receipt.json");
    let verify_path = root.join("target/ripr/workflow/agent-verify.json");
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
    std::fs::write(&receipt_path, &receipt_bytes)
        .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(&verify_path, &verify_bytes)
        .map_err(|error| format!("write verify failed: {error}"))?;

    retain_terminal_evidence(
        &root,
        &finished.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_path,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_path,
            },
        ],
    )?;
    let retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    let after_commitment = std::fs::read_to_string(
        repair_attempt_directory(&root, &retained.repair_attempt_id)
            .join(REPAIR_ATTEMPT_COMMITMENT),
    )
    .map_err(|error| format!("reread before commitment failed: {error}"))?;
    if before_commitment != after_commitment {
        return Err("terminal retention rewrote the immutable before commitment".to_string());
    }
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { path, value } => {
            if !path.contains(retained.repair_attempt_id.as_str()) {
                return Err(format!("retained path left the attempt directory: {path}"));
            }
            if value["repair_attempt"]["attempt_id"] != retained.repair_attempt_id.as_str() {
                return Err("retained receipt is not bound to this attempt".to_string());
            }
        }
        other => return Err(format!("expected issued local receipt, got {other:?}")),
    }

    std::fs::write(
        &receipt_path,
        b"{\"repair_attempt\":{\"attempt_id\":\"other\"}}\n",
    )
    .map_err(|error| format!("overwrite compatibility receipt failed: {error}"))?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => {
            return Err(format!(
                "rewriting the one-slot projection must not drop A's result: {other:?}"
            ));
        }
    }

    let local = root.join(
        find_terminal_artifact_by_role(&retained, TERMINAL_RECEIPT_ROLE)
            .ok_or("missing retained receipt")?
            .path
            .clone(),
    );
    std::fs::write(&local, b"tampered")
        .map_err(|error| format!("tamper local receipt failed: {error}"))?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Unavailable { .. } => {}
        other => {
            return Err(format!(
                "a tampered local receipt must be unavailable, not {other:?}"
            ));
        }
    }

    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

#[test]
fn terminal_receipt_path_escape_is_unavailable() -> Result<(), String> {
    let root = test_repo_root("retain-escape")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "escape")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    // Retain a complete pair through the production path; the escape
    // below is the only defect under test.
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let receipt_source = reports.join("agent-receipt.json");
    let verify_source = root.join("target/ripr/workflow/agent-verify.json");
    std::fs::write(&receipt_source, bound_receipt_bytes(&finished)?)
        .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(&verify_source, b"{\"kind\":\"verify\"}\n")
        .map_err(|error| format!("write verify failed: {error}"))?;
    retain_terminal_evidence(
        &root,
        &finished.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_source,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_source,
            },
        ],
    )?;
    let mut retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    // Point the retained receipt at a same-bytes file outside the attempt.
    let outside = reports.join("other-receipt.json");
    std::fs::write(&outside, bound_receipt_bytes(&finished)?)
        .map_err(|error| format!("write outside receipt failed: {error}"))?;
    let receipt = retained
        .terminal_artifacts
        .iter_mut()
        .find(|artifact| artifact.role == TERMINAL_RECEIPT_ROLE)
        .ok_or("retained pair has no agent_receipt")?;
    receipt.path = display_path(
        outside
            .strip_prefix(&root)
            .map_err(|error| format!("outside receipt is not under root: {error}"))?,
    );
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Unavailable { reason, .. }
            if reason.contains("escapes its attempt") => {}
        other => {
            return Err(format!(
                "a path outside the attempt must be unavailable, not {other:?}"
            ));
        }
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

#[test]
fn terminal_receipt_without_verify_descriptor_is_unavailable() -> Result<(), String> {
    let root = test_repo_root("retain-no-verify-role")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "no-verify-role")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let receipt_source = reports.join("agent-receipt.json");
    let verify_source = root.join("target/ripr/workflow/agent-verify.json");
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
    std::fs::write(&receipt_source, &receipt_bytes)
        .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(&verify_source, &verify_bytes)
        .map_err(|error| format!("write verify failed: {error}"))?;
    retain_terminal_evidence(
        &root,
        &finished.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_source,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_source,
            },
        ],
    )?;
    let mut retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => return Err(format!("the retained pair must read issued: {other:?}")),
    }
    // The before commitment excludes `terminal_artifacts`, so dropping the
    // verify descriptor models a manifest that lost its verify role; the
    // surviving receipt alone must not read `finished_*`.
    retained
        .terminal_artifacts
        .retain(|artifact| artifact.role != TERMINAL_VERIFY_ROLE);
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Unavailable { reason, .. }
            if reason.contains("no agent_verify") => {}
        other => {
            return Err(format!(
                "a receipt without its verify role must be unavailable, not {other:?}"
            ));
        }
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

#[test]
fn pending_terminal_retention_completes_from_a_matching_projection() -> Result<(), String> {
    let root = test_repo_root("retain-pending")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "pending")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    // A qualifying projection: the canonical verify render over the
    // retained before snapshot and a descendant-head after snapshot, plus
    // a verdict-consistent receipt. Commit the finished test edit first
    // so the after snapshot's head descends from the before head.
    run_git(&root, &["add", "tests/target.rs"])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
    let after_path = root.join("target/ripr/workflow/after.json");
    let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root.as_path(),
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:sample",
            "predicate_boundary",
            "src/lib.rs",
            1,
            "strongly_gripped",
        )]),
    )?;
    std::fs::write(&after_path, after_snapshot.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
    let retained_before = root.join(&find_manifest_artifact(&finished, "before_snapshot")?.path);
    let verify = crate::testing::verify_fixture::mint_canonical_verify(
        root.as_path(),
        &retained_before,
        &after_path,
    )?;
    let verify_value: serde_json::Value = serde_json::from_str(&verify)
        .map_err(|error| format!("parse canonical verify failed: {error}"))?;
    let movement = verify_value["changed_seams"][0]["change"]
        .as_str()
        .ok_or("canonical verify lost its seam movement")?;
    if movement != "improved" {
        return Err(format!(
            "canonical verify must record improved movement, got {movement}"
        ));
    }
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let verify_path = root.join("target/ripr/workflow/agent-verify.json");
    std::fs::write(&verify_path, verify.as_bytes())
        .map_err(|error| format!("write verify failed: {error}"))?;
    let verify_bytes =
        std::fs::read(&verify_path).map_err(|error| format!("read verify failed: {error}"))?;
    std::fs::write(
        reports.join("agent-receipt.json"),
        mint_bound_receipt(&finished, movement, &sha256_bytes(&verify_bytes))?,
    )
    .map_err(|error| format!("write receipt failed: {error}"))?;

    if !complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
        return Err("matching compatibility receipt should complete retention".to_string());
    }
    let retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => return Err(format!("pending completion did not retain: {other:?}")),
    }
    if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
        return Err("a second completion must be a no-op".to_string());
    }

    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

#[test]
fn pending_terminal_retention_refuses_a_replaced_verify_projection() -> Result<(), String> {
    let root = test_repo_root("retain-pending-verify")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "pending-verify")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let original_verify = b"{\"kind\":\"verify\",\"attempt\":\"a\"}\n";
    std::fs::write(
        reports.join("agent-receipt.json"),
        bound_receipt_bytes_with_verify(&finished, Some(&sha256_bytes(original_verify)))?,
    )
    .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(
        root.join("target/ripr/workflow/agent-verify.json"),
        b"{\"kind\":\"verify\",\"attempt\":\"b\"}\n",
    )
    .map_err(|error| format!("write replaced verify failed: {error}"))?;

    if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
        return Err(
            "a replaced verify projection must not be retained as A's evidence".to_string(),
        );
    }
    let manifest = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    if !manifest.terminal_artifacts.is_empty() {
        return Err("pending completion must leave terminal_artifacts empty".to_string());
    }

    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 F1: flipping the terminal receipt's verdict strings
/// (`summary.receipt_state`, `summary.next_action.kind`, `seam.change`)
/// and rebinding the manifest digest must read as a binding failure —
/// never `finished` — with an `unconfirmed` disposition and warning.
/// The forgery leaves `/provenance/movement` behind exactly as filed, so
/// the receipt is also internally inconsistent.
#[test]
fn terminal_receipt_forged_verdict_never_reports_finished() -> Result<(), String> {
    let root = test_repo_root("forged-verdict")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "forged")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    // Honest gap-open pair first: the positive control reads issued.
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let receipt_source = reports.join("agent-receipt.json");
    let verify_source = root.join("target/ripr/workflow/agent-verify.json");
    std::fs::write(&receipt_source, &receipt_bytes)
        .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(&verify_source, &verify_bytes)
        .map_err(|error| format!("write verify failed: {error}"))?;
    retain_terminal_evidence(
        &root,
        &finished.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_source,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_source,
            },
        ],
    )?;
    let retained = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => return Err(format!("honest pair must read issued, got {other:?}")),
    }
    // Forge the retained receipt exactly as filed, then rebind the
    // manifest entry (bytes + sha256). The before commitment excludes
    // `terminal_artifacts`, so the manifest itself stays valid.
    let receipt_path = root.join(
        &find_terminal_artifact_by_role(&retained, TERMINAL_RECEIPT_ROLE)
            .ok_or("retained pair has no agent_receipt")?
            .path,
    );
    let raw = std::fs::read(&receipt_path)
        .map_err(|error| format!("read retained receipt failed: {error}"))?;
    let mut forged: serde_json::Value = serde_json::from_slice(&raw)
        .map_err(|error| format!("parse retained receipt failed: {error}"))?;
    forged["summary"]["receipt_state"] =
        serde_json::Value::String("receipt_movement_improved".to_string());
    forged["summary"]["next_action"]["kind"] = serde_json::Value::String("improved".to_string());
    forged["seam"]["change"] = serde_json::Value::String("improved".to_string());
    if forged["provenance"]["movement"] != "unchanged" {
        return Err("forgery precondition lost its unchanged movement".to_string());
    }
    let mut forged_bytes = serde_json::to_vec_pretty(&forged)
        .map_err(|error| format!("serialize forged receipt failed: {error}"))?;
    forged_bytes.push(b'\n');
    let forged_manifest =
        rewrite_retained_terminal_artifact(&root, &retained, TERMINAL_RECEIPT_ROLE, &forged_bytes)?;
    match load_attempt_terminal_receipt(&root, &forged_manifest) {
        AttemptTerminalReceipt::Unavailable { reason, .. } if reason.contains("verdict") => {}
        other => {
            return Err(format!(
                "a forged verdict must fail verdict binding, got {other:?}"
            ));
        }
    }
    let report = crate::app::agent_status::build_agent_status_report_from(&root, &root, None);
    let attempt = report
        .repair_attempts
        .iter()
        .find(|attempt| attempt.attempt_id == forged_manifest.repair_attempt_id.as_str())
        .ok_or("status lost the forged attempt")?;
    if attempt.disposition == "finished" {
        return Err("a forged verdict must never report finished".to_string());
    }
    if attempt.disposition != "unconfirmed" {
        return Err(format!(
            "a forged verdict must read unconfirmed, got {}",
            attempt.disposition
        ));
    }
    if !report
        .warnings
        .iter()
        .any(|warning| warning.kind == "repair_receipt_unconfirmed")
    {
        return Err("a forged verdict must warn it is unconfirmed".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 F2: planted workflow receipt+verify files that are 4-field bound
/// and digest-consistent — but verdict-inconsistent and non-canonical —
/// must not be promoted by pending retention, and status must not read
/// them as finished through the legacy fallback either.
#[test]
fn pending_terminal_retention_refuses_planted_projection() -> Result<(), String> {
    let root = test_repo_root("planted-retention")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "planted")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    // The plant passes the old checks: the receipt is 4-field bound and
    // records the planted verify's digest. It claims improved while the
    // verify records unchanged, and the hand-shaped verify is not the
    // canonical render of the named snapshots.
    let (_, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
    let (receipt_bytes, _) = mint_bound_receipt_pair(&root, &finished, "improved")?;
    let mut planted: serde_json::Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("parse planted receipt failed: {error}"))?;
    planted["provenance"]["verify_artifact"]["sha256"] =
        serde_json::Value::String(sha256_bytes(&verify_bytes));
    let mut planted_bytes = serde_json::to_vec_pretty(&planted)
        .map_err(|error| format!("serialize planted receipt failed: {error}"))?;
    planted_bytes.push(b'\n');
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    std::fs::write(reports.join("agent-receipt.json"), &planted_bytes)
        .map_err(|error| format!("plant receipt failed: {error}"))?;
    std::fs::write(
        root.join("target/ripr/workflow/agent-verify.json"),
        &verify_bytes,
    )
    .map_err(|error| format!("plant verify failed: {error}"))?;
    if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
        return Err("a planted projection must not complete retention".to_string());
    }
    let manifest = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    if !manifest.terminal_artifacts.is_empty() {
        return Err("a refused plant must leave terminal_artifacts empty".to_string());
    }
    let report = crate::app::agent_status::build_agent_status_report_from(&root, &root, None);
    let attempt = report
        .repair_attempts
        .iter()
        .find(|attempt| attempt.attempt_id == finished.repair_attempt_id.as_str())
        .ok_or("status lost the planted attempt")?;
    if attempt.disposition == "finished" {
        return Err("a planted projection must never report finished".to_string());
    }
    if attempt.disposition != "unconfirmed" {
        return Err(format!(
            "a planted projection must read unconfirmed, got {}",
            attempt.disposition
        ));
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// Pending retention runs the full canonical receipt-issuance validation,
/// not just binding and consistency: a verdict-consistent pair that is
/// not the canonical render of the named snapshots must still be refused.
/// This isolates the canonical gate — the consistency gate alone would
/// admit this pair. The legacy status read refuses it too, through the
/// same canonical admission over the still-present snapshots.
#[test]
fn pending_terminal_retention_requires_canonical_verify() -> Result<(), String> {
    let root = test_repo_root("retention-canonical")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "canonical")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    // Fully consistent improved pair, but hand-shaped: no canonical
    // render of the named snapshots can match it.
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    std::fs::write(reports.join("agent-receipt.json"), &receipt_bytes)
        .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(
        root.join("target/ripr/workflow/agent-verify.json"),
        &verify_bytes,
    )
    .map_err(|error| format!("write verify failed: {error}"))?;
    // The snapshots are present, so readers can evaluate canonical
    // admission against them.
    let after_path = root.join("target/ripr/workflow/after.json");
    let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root.as_path(),
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:sample",
            "predicate_boundary",
            "src/lib.rs",
            1,
            "strongly_gripped",
        )]),
    )?;
    std::fs::write(&after_path, after_snapshot.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
    if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
        return Err("a non-canonical projection must not complete retention".to_string());
    }
    let manifest = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    if !manifest.terminal_artifacts.is_empty() {
        return Err("a refused projection must leave terminal_artifacts empty".to_string());
    }
    match canonically_admit_terminal_pair(&root, &verify_bytes) {
        CanonicalAdmission::Refused { .. } => {}
        other => {
            return Err(format!(
                "a non-canonical projection must be refused admission, got {other:?}"
            ));
        }
    }
    let (disposition, warned) = cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
    if disposition == "finished" {
        return Err("a non-canonical projection must never report finished".to_string());
    }
    if disposition != "unconfirmed" {
        return Err(format!(
            "a refused non-canonical projection must read unconfirmed, got {disposition}"
        ));
    }
    if !warned {
        return Err("a refused non-canonical projection must warn it is unconfirmed".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 review R1: a retained receipt rewritten to another seam — with
/// the same movement and a rebound manifest digest — must fail seam
/// binding, never report finished. Each rendered seam field binds
/// independently.
#[test]
fn terminal_receipt_wrong_seam_never_reports_finished() -> Result<(), String> {
    let root = test_repo_root("wrong-seam")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "wrong-seam")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
    let retained = retain_minted_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => return Err(format!("honest pair must read issued, got {other:?}")),
    }
    // Each seam field binds independently: breaking either one alone
    // fails the shared validator while the other still matches.
    let honest: serde_json::Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("parse honest receipt failed: {error}"))?;
    for pointer in ["/seam/seam_id", "/provenance/seam_id"] {
        let mut broken = honest.clone();
        let slot = broken
            .pointer_mut(pointer)
            .ok_or_else(|| format!("honest receipt lost {pointer}"))?;
        *slot = serde_json::Value::String("seam:other".to_string());
        match validate_issued_receipt_evidence(&root, &finished, &broken, &verify_bytes) {
            Err(reason) if reason.contains("is not the attempt seam") => {}
            other => {
                return Err(format!(
                    "breaking {pointer} alone must fail seam binding, got {other:?}"
                ));
            }
        }
    }
    let raw = std::fs::read(
        root.join(
            &find_terminal_artifact_by_role(&retained, TERMINAL_RECEIPT_ROLE)
                .ok_or("retained pair has no agent_receipt")?
                .path,
        ),
    )
    .map_err(|error| format!("read retained receipt failed: {error}"))?;
    let mut forged: serde_json::Value = serde_json::from_slice(&raw)
        .map_err(|error| format!("parse retained receipt failed: {error}"))?;
    // Same movement, another seam: the verdict checks alone would pass.
    forged["seam"]["seam_id"] = serde_json::Value::String("seam:other".to_string());
    forged["provenance"]["seam_id"] = serde_json::Value::String("seam:other".to_string());
    let mut forged_bytes = serde_json::to_vec_pretty(&forged)
        .map_err(|error| format!("serialize forged receipt failed: {error}"))?;
    forged_bytes.push(b'\n');
    let forged_manifest =
        rewrite_retained_terminal_artifact(&root, &retained, TERMINAL_RECEIPT_ROLE, &forged_bytes)?;
    match load_attempt_terminal_receipt(&root, &forged_manifest) {
        AttemptTerminalReceipt::Unavailable { reason, .. }
            if reason.contains("is not the attempt seam") => {}
        other => {
            return Err(format!(
                "a wrong-seam receipt must fail seam binding, got {other:?}"
            ));
        }
    }
    let (disposition, warned) =
        cli_disposition_for(&root, forged_manifest.repair_attempt_id.as_str())?;
    if disposition == "finished" {
        return Err("a wrong-seam receipt must never report finished".to_string());
    }
    if disposition != "unconfirmed" {
        return Err(format!(
            "a wrong-seam receipt must read unconfirmed, got {disposition}"
        ));
    }
    if !warned {
        return Err("a wrong-seam receipt must warn it is unconfirmed".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 review R1 (legacy path): a workflow receipt rewritten to another
/// seam — digest-consistent with its verify document — must read
/// unconfirmed through the legacy fallback, never finished, and must not
/// be promoted.
#[test]
fn legacy_workflow_receipt_wrong_seam_is_unconfirmed() -> Result<(), String> {
    let root = test_repo_root("wrong-seam-legacy")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "wrong-seam")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
    let mut planted: serde_json::Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("parse planted receipt failed: {error}"))?;
    planted["seam"]["seam_id"] = serde_json::Value::String("seam:other".to_string());
    planted["provenance"]["seam_id"] = serde_json::Value::String("seam:other".to_string());
    // The verify digest still matches: only the seam binding is broken.
    let mut planted_bytes = serde_json::to_vec_pretty(&planted)
        .map_err(|error| format!("serialize planted receipt failed: {error}"))?;
    planted_bytes.push(b'\n');
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    std::fs::write(reports.join("agent-receipt.json"), &planted_bytes)
        .map_err(|error| format!("plant receipt failed: {error}"))?;
    std::fs::write(
        root.join("target/ripr/workflow/agent-verify.json"),
        &verify_bytes,
    )
    .map_err(|error| format!("plant verify failed: {error}"))?;
    if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
        return Err("a wrong-seam projection must not complete retention".to_string());
    }
    let (disposition, warned) = cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
    if disposition == "finished" {
        return Err("a wrong-seam projection must never report finished".to_string());
    }
    if disposition != "unconfirmed" {
        return Err(format!(
            "a wrong-seam projection must read unconfirmed, got {disposition}"
        ));
    }
    if !warned {
        return Err("a wrong-seam projection must warn it is unconfirmed".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 review R5: a retained receipt whose status says `advisory` while
/// its own recorded analysis-outcome projection still says incomplete is
/// a status-only forgery: it must fail status binding, never finished. A
/// consistent incomplete pair stays issued as the control.
#[test]
fn terminal_receipt_status_flip_never_reports_finished() -> Result<(), String> {
    let root = test_repo_root("status-flip")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "status-flip")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
    let retained = retain_minted_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => return Err(format!("honest pair must read issued, got {other:?}")),
    }
    // Consistent incomplete control: status and projection agree, so the
    // pair stays issued (the gap simply does not read closed).
    let mut control: serde_json::Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("parse retained receipt failed: {error}"))?;
    control["status"] = serde_json::Value::String("incomplete".to_string());
    control["analysis_outcome_status"] = serde_json::Value::String("incomplete".to_string());
    let mut control_bytes = serde_json::to_vec_pretty(&control)
        .map_err(|error| format!("serialize control receipt failed: {error}"))?;
    control_bytes.push(b'\n');
    let control_manifest = rewrite_retained_terminal_artifact(
        &root,
        &retained,
        TERMINAL_RECEIPT_ROLE,
        &control_bytes,
    )?;
    match load_attempt_terminal_receipt(&root, &control_manifest) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => {
            return Err(format!(
                "a consistent incomplete receipt must stay issued, got {other:?}"
            ));
        }
    }
    // The attack: the projection says incomplete, the status says advisory.
    let mut forged: serde_json::Value = serde_json::from_slice(&control_bytes)
        .map_err(|error| format!("parse control receipt failed: {error}"))?;
    forged["status"] = serde_json::Value::String("advisory".to_string());
    let mut forged_bytes = serde_json::to_vec_pretty(&forged)
        .map_err(|error| format!("serialize forged receipt failed: {error}"))?;
    forged_bytes.push(b'\n');
    let forged_manifest = rewrite_retained_terminal_artifact(
        &root,
        &control_manifest,
        TERMINAL_RECEIPT_ROLE,
        &forged_bytes,
    )?;
    match load_attempt_terminal_receipt(&root, &forged_manifest) {
        AttemptTerminalReceipt::Unavailable { reason, .. }
            if reason.contains("does not match its recorded analysis outcome status") => {}
        other => {
            return Err(format!(
                "a status-flipped receipt must fail status binding, got {other:?}"
            ));
        }
    }
    let (disposition, warned) =
        cli_disposition_for(&root, forged_manifest.repair_attempt_id.as_str())?;
    if disposition == "finished" {
        return Err("a status-flipped receipt must never report finished".to_string());
    }
    if disposition != "unconfirmed" {
        return Err(format!(
            "a status-flipped receipt must read unconfirmed, got {disposition}"
        ));
    }
    if !warned {
        return Err("a status-flipped receipt must warn it is unconfirmed".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 review R6+R7: a joint rewrite of the verify document (seam
/// change) and receipt (verdict fields), with the receipt's verify
/// digest rebound, passes digest-plus-verdict validation — but the
/// rewritten verify is not the canonical render of the still-present
/// snapshots, so pending promotion must refuse it and readers must
/// stay unconfirmed. Retained reads are validator-only by design: a
/// retained pair claims a historical basis the live snapshots
/// legitimately advance past, so admission is enforced at the
/// promotion boundary, not at retained read.
#[test]
fn terminal_pair_joint_forgery_with_present_snapshots_is_refused() -> Result<(), String> {
    let root = test_repo_root("joint-forgery")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "joint")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    // Honest canonical unchanged pair: commit the focused test so the
    // after snapshot descends, then mint through the production render.
    run_git(&root, &["add", "tests/target.rs"])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
    let after_path = root.join("target/ripr/workflow/after.json");
    let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root.as_path(),
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:sample",
            "predicate_boundary",
            "src/lib.rs",
            1,
            "weakly_gripped",
        )]),
    )?;
    std::fs::write(&after_path, after_snapshot.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
    let retained_before = root.join(&find_manifest_artifact(&finished, "before_snapshot")?.path);
    let verify = crate::testing::verify_fixture::mint_canonical_verify(
        root.as_path(),
        &retained_before,
        &after_path,
    )?;
    let verify_value: serde_json::Value = serde_json::from_str(&verify)
        .map_err(|error| format!("parse canonical verify failed: {error}"))?;
    let movement = verify_value["unchanged_seams"][0]["change"]
        .as_str()
        .ok_or("canonical verify lost its seam movement")?;
    if movement != "unchanged" {
        return Err(format!(
            "canonical verify must record unchanged movement, got {movement}"
        ));
    }
    let verify_bytes = verify.into_bytes();
    let receipt_bytes = mint_bound_receipt(&finished, "unchanged", &sha256_bytes(&verify_bytes))?;
    // Positive control: the honest canonical pair is admitted. The
    // attempt stays unretained so the forged projection below can drive
    // pending promotion (promotion is a no-op once terminal artifacts
    // exist, which would make the refusal assertion vacuous).
    match canonically_admit_terminal_pair(&root, &verify_bytes) {
        CanonicalAdmission::Admitted => {}
        other => return Err(format!("honest pair must be admitted, got {other:?}")),
    }
    // Joint rewrite: the verify seam change and every receipt verdict
    // field move to improved together, with the digest and both manifest
    // entries rebound. Digest-plus-verdict validation passes by
    // construction; only canonical admission can refuse it.
    // The joint rewrite lands as a never-promoted pending projection
    // in the compatibility files, not as retained bytes.
    let mut forged_verify: serde_json::Value = serde_json::from_slice(&verify_bytes)
        .map_err(|error| format!("parse honest verify failed: {error}"))?;
    let unchanged = forged_verify["unchanged_seams"]
        .as_array_mut()
        .ok_or("retained verify lost unchanged_seams")?
        .pop()
        .ok_or("retained verify lost its seam row")?;
    let mut improved_row = unchanged;
    improved_row["change"] = serde_json::Value::String("improved".to_string());
    improved_row["after"] = serde_json::Value::String("strongly_gripped".to_string());
    forged_verify["changed_seams"]
        .as_array_mut()
        .ok_or("retained verify lost changed_seams")?
        .push(improved_row);
    forged_verify["summary"]["unchanged"] = serde_json::json!(0);
    forged_verify["summary"]["improved"] = serde_json::json!(1);
    let mut forged_verify_bytes = serde_json::to_vec_pretty(&forged_verify)
        .map_err(|error| format!("serialize forged verify failed: {error}"))?;
    forged_verify_bytes.push(b'\n');
    let mut forged_receipt: serde_json::Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("parse honest receipt failed: {error}"))?;
    forged_receipt["seam"]["change"] = serde_json::Value::String("improved".to_string());
    forged_receipt["provenance"]["movement"] = serde_json::Value::String("improved".to_string());
    forged_receipt["summary"]["receipt_state"] =
        serde_json::Value::String("receipt_movement_improved".to_string());
    forged_receipt["summary"]["next_action"]["kind"] =
        serde_json::Value::String("improved".to_string());
    forged_receipt["provenance"]["verify_artifact"]["sha256"] =
        serde_json::Value::String(sha256_bytes(&forged_verify_bytes));
    let mut forged_receipt_bytes = serde_json::to_vec_pretty(&forged_receipt)
        .map_err(|error| format!("serialize forged receipt failed: {error}"))?;
    forged_receipt_bytes.push(b'\n');
    // The validator alone passes: prove the joint rewrite is consistent.
    let forged_value: serde_json::Value = serde_json::from_slice(&forged_receipt_bytes)
        .map_err(|error| format!("parse forged receipt failed: {error}"))?;
    validate_issued_receipt_evidence(&root, &finished, &forged_value, &forged_verify_bytes)
        .map_err(|error| format!("joint forgery must pass the validator: {error}"))?;
    // ...but canonical admission refuses it, so pending promotion must
    // refuse it and readers stay unconfirmed.
    match canonically_admit_terminal_pair(&root, &forged_verify_bytes) {
        CanonicalAdmission::Refused { .. } => {}
        other => {
            return Err(format!(
                "joint forgery must be refused admission, got {other:?}"
            ));
        }
    }
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    std::fs::write(reports.join("agent-receipt.json"), &forged_receipt_bytes)
        .map_err(|error| format!("write forged receipt failed: {error}"))?;
    std::fs::write(
        root.join("target/ripr/workflow/agent-verify.json"),
        &forged_verify_bytes,
    )
    .map_err(|error| format!("write forged verify failed: {error}"))?;
    if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
        return Err("a jointly forged projection must not complete retention".to_string());
    }
    let manifest = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    if !manifest.terminal_artifacts.is_empty() {
        return Err("a refused projection must leave terminal_artifacts empty".to_string());
    }
    let (disposition, warned) = cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
    if disposition == "finished" {
        return Err("a jointly forged pair must never report finished".to_string());
    }
    if disposition != "unconfirmed" {
        return Err(format!(
            "a jointly forged pair must read unconfirmed, got {disposition}"
        ));
    }
    if !warned {
        return Err("a jointly forged pair must warn it is unconfirmed".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 CI regression: a retained honest pair keeps its reading after
/// a later attempt advances the live shared snapshots. Canonical
/// admission is enforced at promotion, never at retained read, so the
/// earlier attempt still reports its retained outcome once its
/// historical basis is no longer live.
#[test]
fn retained_honest_pair_survives_later_snapshot_advance() -> Result<(), String> {
    let root = test_repo_root("retained-advance")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "advance")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    run_git(&root, &["add", "tests/target.rs"])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
    let after_path = root.join("target/ripr/workflow/after.json");
    let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root.as_path(),
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:sample",
            "predicate_boundary",
            "src/lib.rs",
            1,
            "weakly_gripped",
        )]),
    )?;
    std::fs::write(&after_path, after_snapshot.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
    let retained_before = root.join(&find_manifest_artifact(&finished, "before_snapshot")?.path);
    let verify = crate::testing::verify_fixture::mint_canonical_verify(
        root.as_path(),
        &retained_before,
        &after_path,
    )?;
    let verify_bytes = verify.into_bytes();
    let receipt_bytes = mint_bound_receipt(&finished, "unchanged", &sha256_bytes(&verify_bytes))?;
    let retained = retain_minted_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => return Err(format!("honest pair must read issued, got {other:?}")),
    }
    let (first_disposition, _) = cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
    // A later attempt advances the live shared after snapshot. The
    // retained pair's basis is historical; the advance must not
    // un-issue it.
    let advanced = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root.as_path(),
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:sample",
            "predicate_boundary",
            "src/lib.rs",
            1,
            "strongly_gripped",
        )]),
    )?;
    std::fs::write(&after_path, advanced.as_bytes())
        .map_err(|error| format!("advance {} failed: {error}", after_path.display()))?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => {
            return Err(format!(
                "honest pair must stay issued after the snapshots advance, got {other:?}"
            ));
        }
    }
    let (later_disposition, _) = cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
    if later_disposition != first_disposition {
        return Err(format!(
            "honest pair must keep disposition {first_disposition} after the snapshots advance, got {later_disposition}"
        ));
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #3056: `before_produced_from_dirty` / `after_produced_from_dirty` are
/// read-time Historical observations like `artifact_currentness`, so a
/// verify document minted before they existed (or when the artifact was
/// still current) must stay admitted after the artifact became
/// historical-and-dirty-produced. Dropping the two `remove()` strips in
/// `canonically_admit_terminal_pair` makes the flagless pair refused.
#[test]
fn terminal_pair_minted_without_produced_from_dirty_stays_admitted() -> Result<(), String> {
    let root = test_repo_root("produced-from-dirty-strip")?;
    let dirty_source = root.join("src/lib.rs");
    std::fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("create src failed: {error}"))?;
    std::fs::write(&dirty_source, "pub fn sample() {}\n")
        .map_err(|error| format!("write {} failed: {error}", dirty_source.display()))?;
    let seams = || {
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:sample",
            "predicate_boundary",
            "src/lib.rs",
            1,
            "weakly_gripped",
        )])
    };
    // Before snapshot minted while the worktree is dirty (untracked Rust
    // source), then HEAD advances so it classifies as Historical.
    let before_path = root.join("before.json");
    let before =
        crate::testing::verify_fixture::mint_repo_exposure_snapshot(root.as_path(), seams())?;
    std::fs::write(&before_path, before.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", before_path.display()))?;
    run_git(&root, &["add", "src/lib.rs"])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "advance"])?;
    let after_path = root.join("after.json");
    let after =
        crate::testing::verify_fixture::mint_repo_exposure_snapshot(root.as_path(), seams())?;
    std::fs::write(&after_path, after.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
    let verify = crate::testing::verify_fixture::mint_canonical_verify(
        root.as_path(),
        &before_path,
        &after_path,
    )?;
    let mut flagged: serde_json::Value = serde_json::from_str(&verify)
        .map_err(|error| format!("parse canonical verify failed: {error}"))?;
    // Precondition: the current canonical render really carries the flag,
    // otherwise the strip would be vacuous.
    if flagged["before_produced_from_dirty"] != serde_json::json!(true) {
        return Err("canonical render must carry before_produced_from_dirty".to_string());
    }
    // Control: the flagged document is admitted as-is.
    match canonically_admit_terminal_pair(root.as_path(), verify.as_bytes()) {
        CanonicalAdmission::Admitted => {}
        other => return Err(format!("flagged pair must be admitted, got {other:?}")),
    }
    // A document minted without the flag is admitted too.
    if let Some(object) = flagged.as_object_mut() {
        object.remove("before_produced_from_dirty");
        object.remove("after_produced_from_dirty");
    }
    let flagless = serde_json::to_vec_pretty(&flagged)
        .map_err(|error| format!("serialize flagless verify failed: {error}"))?;
    match canonically_admit_terminal_pair(root.as_path(), &flagless) {
        CanonicalAdmission::Admitted => {}
        other => return Err(format!("flagless pair must be admitted, got {other:?}")),
    }
    // Negative control: the strip is scoped to the two flags; any other
    // divergence is still refused.
    flagged["summary"]["unchanged"] = serde_json::json!(99);
    let tampered = serde_json::to_vec_pretty(&flagged)
        .map_err(|error| format!("serialize tampered verify failed: {error}"))?;
    match canonically_admit_terminal_pair(root.as_path(), &tampered) {
        CanonicalAdmission::Refused { .. } => {}
        other => return Err(format!("tampered pair must be refused, got {other:?}")),
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 review: a pending projection whose verify names a missing
/// after snapshot must stay unconfirmed. The validator binds digest,
/// seam, verdict, and status but does not check after-path existence,
/// so without fail-closed unavailable handling the legacy fallback
/// would issue a gap-closing receipt from an unevaluable basis.
#[test]
fn pending_pair_naming_missing_snapshot_stays_unconfirmed() -> Result<(), String> {
    let root = test_repo_root("missing-after")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "missing")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    run_git(&root, &["add", "tests/target.rs"])?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "focused test"])?;
    let after_path = root.join("target/ripr/workflow/after.json");
    let after_snapshot = crate::testing::verify_fixture::mint_repo_exposure_snapshot(
        root.as_path(),
        serde_json::json!([crate::testing::verify_fixture::snapshot_seam(
            "seam:sample",
            "predicate_boundary",
            "src/lib.rs",
            1,
            "weakly_gripped",
        )]),
    )?;
    std::fs::write(&after_path, after_snapshot.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", after_path.display()))?;
    let retained_before = root.join(&find_manifest_artifact(&finished, "before_snapshot")?.path);
    let verify = crate::testing::verify_fixture::mint_canonical_verify(
        root.as_path(),
        &retained_before,
        &after_path,
    )?;
    // Control: the honest canonical pair is admitted while its basis
    // is present.
    match canonically_admit_terminal_pair(root.as_path(), verify.as_bytes()) {
        CanonicalAdmission::Admitted => {}
        other => return Err(format!("honest pair must be admitted, got {other:?}")),
    }
    // Attack: point inputs.after at a missing path and rebind the
    // receipt's verify digest so the validator still passes.
    let mut forged_verify: serde_json::Value = serde_json::from_str(&verify)
        .map_err(|error| format!("parse honest verify failed: {error}"))?;
    forged_verify["inputs"]["after"] =
        serde_json::Value::String("target/ripr/workflow/after.gone.json".to_string());
    let mut forged_verify_bytes = serde_json::to_vec_pretty(&forged_verify)
        .map_err(|error| format!("serialize forged verify failed: {error}"))?;
    forged_verify_bytes.push(b'\n');
    let receipt_bytes =
        mint_bound_receipt(&finished, "unchanged", &sha256_bytes(&forged_verify_bytes))?;
    let receipt_value: serde_json::Value = serde_json::from_slice(&receipt_bytes)
        .map_err(|error| format!("parse forged receipt failed: {error}"))?;
    validate_issued_receipt_evidence(&root, &finished, &receipt_value, &forged_verify_bytes)
        .map_err(|error| format!("missing-basis pair must pass the validator: {error}"))?;
    match canonically_admit_terminal_pair(&root, &forged_verify_bytes) {
        CanonicalAdmission::Unavailable { .. } => {}
        other => {
            return Err(format!(
                "missing-basis pair must be unavailable, not {other:?}"
            ));
        }
    }
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    std::fs::write(reports.join("agent-receipt.json"), &receipt_bytes)
        .map_err(|error| format!("write forged receipt failed: {error}"))?;
    std::fs::write(
        root.join("target/ripr/workflow/agent-verify.json"),
        &forged_verify_bytes,
    )
    .map_err(|error| format!("write forged verify failed: {error}"))?;
    if complete_pending_terminal_retention(&root, finished.repair_attempt_id.as_str())? {
        return Err("a missing-basis projection must not complete retention".to_string());
    }
    let (disposition, warned) = cli_disposition_for(&root, finished.repair_attempt_id.as_str())?;
    if disposition == "finished" {
        return Err("a missing-basis pair must never report finished".to_string());
    }
    if disposition != "unconfirmed" {
        return Err(format!(
            "a missing-basis pair must read unconfirmed, got {disposition}"
        ));
    }
    if !warned {
        return Err("a missing-basis pair must warn it is unconfirmed".to_string());
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

/// #5256 review R6 residual: a validator-consistent pair whose snapshots
/// are gone (historical) keeps its validator-only reading: canonical
/// admission is unavailable, not a refusal.
#[test]
fn historical_pair_without_snapshots_stays_readable() -> Result<(), String> {
    let root = test_repo_root("historical-readable")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "historical")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "improved")?;
    let retained = retain_minted_pair(&root, &finished, &receipt_bytes, &verify_bytes)?;
    // The minted after snapshot was never written: the pair is historical.
    match canonically_admit_terminal_pair(&root, &verify_bytes) {
        CanonicalAdmission::Unavailable { .. } => {}
        other => {
            return Err(format!(
                "a pair with gone snapshots must be unavailable, not {other:?}"
            ));
        }
    }
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { .. } => {}
        other => {
            return Err(format!(
                "a historical consistent pair must stay issued, got {other:?}"
            ));
        }
    }
    let (disposition, _) = cli_disposition_for(&root, retained.repair_attempt_id.as_str())?;
    if disposition != "finished" {
        return Err(format!(
            "a historical improved pair must still report finished, got {disposition}"
        ));
    }
    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

#[test]
fn restored_attempt_may_replace_unpublished_terminal_files() -> Result<(), String> {
    let root = test_repo_root("retain-restore")?;
    let prepared = prepare_sample_attempt(&root, "seam:sample", "restore")?;
    let finished = finish_sample_attempt(&root, &prepared)?;
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports)
        .map_err(|error| format!("create {} failed: {error}", reports.display()))?;
    let receipt_path = reports.join("agent-receipt.json");
    let verify_path = root.join("target/ripr/workflow/agent-verify.json");
    let (receipt_bytes, verify_bytes) = mint_bound_receipt_pair(&root, &finished, "unchanged")?;
    std::fs::write(&receipt_path, &receipt_bytes)
        .map_err(|error| format!("write receipt failed: {error}"))?;
    std::fs::write(&verify_path, &verify_bytes)
        .map_err(|error| format!("write verify failed: {error}"))?;
    retain_terminal_evidence(
        &root,
        &finished.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_path,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_path,
            },
        ],
    )?;

    restore_repair_attempt_to_awaiting_edit(&root, &finished.repair_attempt_id)?;
    let restored = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    let packet = root.join(&find_manifest_artifact(&restored, "agent_packet")?.path);
    finish_repair_attempt(
        &root,
        &finished.repair_attempt_id,
        &packet,
        HeadMovement::AdmitDescendantCommits,
    )?;
    let retried = load_repair_attempt_manifest(&root, &finished.repair_attempt_id)?;
    let (retried_receipt_bytes, retried_verify_bytes) =
        mint_bound_receipt_pair(&root, &retried, "unchanged")?;
    let mut receipt: serde_json::Value = serde_json::from_slice(&retried_receipt_bytes)
        .map_err(|error| format!("parse retried receipt: {error}"))?;
    // The marker changes the receipt bytes only; the recorded verify
    // digest still covers the retried verify bytes minted above.
    receipt["generated_at"] = serde_json::json!("retry");
    std::fs::write(
        &receipt_path,
        serde_json::to_vec_pretty(&receipt)
            .map_err(|error| format!("serialize retried receipt: {error}"))?,
    )
    .map_err(|error| format!("write retried receipt failed: {error}"))?;
    std::fs::write(&verify_path, &retried_verify_bytes)
        .map_err(|error| format!("write retried verify failed: {error}"))?;

    retain_terminal_evidence(
        &root,
        &retried.repair_attempt_id,
        &[
            BeforeArtifactSource {
                role: TERMINAL_RECEIPT_ROLE,
                path: &receipt_path,
            },
            BeforeArtifactSource {
                role: TERMINAL_VERIFY_ROLE,
                path: &verify_path,
            },
        ],
    )?;
    let retained = load_repair_attempt_manifest(&root, &retried.repair_attempt_id)?;
    match load_attempt_terminal_receipt(&root, &retained) {
        AttemptTerminalReceipt::Issued { value, .. } => {
            if value["generated_at"] != "retry" {
                return Err("retry must retain the new receipt bytes".to_string());
            }
        }
        other => return Err(format!("expected issued retried receipt, got {other:?}")),
    }

    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

#[test]
fn explicit_store_before_and_after_share_identity_and_stay_isolated() -> Result<(), String> {
    let root = test_repo_root("store-roundtrip")?;
    let alt = Path::new("target/ripr/alt-attempts");
    let first = {
        let workflow = root.join("target/ripr/workflow");
        std::fs::create_dir_all(&workflow)
            .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
        let before = workflow.join("before-alt.json");
        let packet = workflow.join("packet-alt.json");
        let baseline = workflow.join("baseline-alt.json");
        std::fs::write(&before, b"{}")
            .map_err(|error| format!("write {} failed: {error}", before.display()))?;
        let packet_text = serde_json::json!({
            "seam_id": "seam:alt",
            "allowed_edit_surface": ["tests/target.rs"],
            "forbidden_files": []
        })
        .to_string();
        std::fs::write(&packet, packet_text.as_bytes())
            .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
        let policy = edit_cage_policy_from_packet(&packet_text, "seam:alt")?;
        write_edit_cage_baseline(&root, &baseline, &policy)?;
        begin_repair_attempt_with(BeginRepairAttemptOptions {
            root: &root,
            root_argument: &root,
            seam_id: "seam:alt",
            sources: &[
                BeforeArtifactSource {
                    role: "before_snapshot",
                    path: &before,
                },
                BeforeArtifactSource {
                    role: "agent_packet",
                    path: &packet,
                },
                BeforeArtifactSource {
                    role: "edit_cage_baseline",
                    path: &baseline,
                },
            ],
            expected_repository_head: None,
            next_command_suffix: None,
            store: Some(alt),
        })?
    };
    if first.manifest.store.is_none() {
        return Err("explicit store omitted its manifest identity".to_string());
    }
    if !first.manifest.next_command.contains("--store")
        || !first
            .manifest
            .next_command
            .contains("target/ripr/alt-attempts")
    {
        return Err(format!(
            "explicit next command lost --store: {}",
            first.manifest.next_command
        ));
    }
    let encoded = serde_json::to_value(&first.manifest)
        .map_err(|error| format!("encode explicit manifest failed: {error}"))?;
    if encoded.get("store").and_then(|value| value.get("locator"))
        != Some(&serde_json::Value::String(
            "target/ripr/alt-attempts".to_string(),
        ))
    {
        return Err(format!(
            "explicit store identity was not retained: {encoded}"
        ));
    }

    let resolved = resolve_awaiting_repair_attempt_from(
        &root,
        Some(alt),
        Some(first.manifest.repair_attempt_id.as_str()),
        None,
    )?;
    if resolved.attempt_id != first.manifest.repair_attempt_id {
        return Err("explicit after resolved a different attempt".to_string());
    }

    let default_miss = resolve_awaiting_repair_attempt(
        &root,
        Some(first.manifest.repair_attempt_id.as_str()),
        None,
    );
    match default_miss {
        Err(error) if error.contains("not found") => {}
        other => {
            return Err(format!(
                "default store must not see an explicit-store attempt: {other:?}"
            ));
        }
    }

    let other = Path::new("target/ripr/other-attempts");
    let other_miss = resolve_awaiting_repair_attempt_from(
        &root,
        Some(other),
        Some(first.manifest.repair_attempt_id.as_str()),
        None,
    );
    match other_miss {
        Err(error) if error.contains("does not fall back") || error.contains("not found") => {}
        other => {
            return Err(format!(
                "a second explicit store must not resolve the first: {other:?}"
            ));
        }
    }

    let defaulted = prepare_sample_attempt(&root, "seam:default", "default")?;
    if defaulted.manifest.store.is_some() {
        return Err("default store leaked a manifest store object".to_string());
    }
    if defaulted.manifest.next_command.contains("--store") {
        return Err(format!(
            "default next command named --store: {}",
            defaulted.manifest.next_command
        ));
    }
    let default_bytes = serde_json::to_vec(&defaulted.manifest)
        .map_err(|error| format!("encode default manifest failed: {error}"))?;
    if default_bytes
        .windows(7)
        .any(|window| window == b"\"store\"")
    {
        return Err("default manifest serialized a store field".to_string());
    }

    std::fs::remove_dir_all(&root)
        .map_err(|error| format!("remove {} failed: {error}", root.display()))?;
    Ok(())
}

#[test]
fn gap_bound_receipt_closure_needs_a_closed_bound_gap_in_verify_and_receipt() -> Result<(), String>
{
    let gap = "gap:typescript:typescript_preview:1a2b3c4d";
    let bound = serde_json::json!({
        "gap_id": gap, "before_classification": "weakly_exposed",
        "after_classification": "exposed", "file": "src/a.ts", "line": 5, "closed": true
    });
    let verify = serde_json::json!({ "bound_gap": bound });
    let receipt = serde_json::json!({ "bound_gap": bound });
    // Positive: closed in both documents, identical.
    validate_gap_bound_receipt_closure(true, gap, &verify, &receipt)?;
    // A seam-bound attempt is not subject to the gap rule.
    validate_gap_bound_receipt_closure(false, gap, &serde_json::json!({}), &receipt)?;

    let mut open = bound.clone();
    open["closed"] = serde_json::json!(false);
    let mut other_gap = bound.clone();
    other_gap["gap_id"] = serde_json::json!("gap:typescript:typescript_preview:ffff");
    let mut edited = bound.clone();
    edited["after_classification"] = serde_json::json!("reachable_unrevealed");
    for (label, verify, receipt) in [
        (
            "verify has no bound_gap",
            serde_json::json!({}),
            receipt.clone(),
        ),
        (
            "verify bound_gap is not closed",
            serde_json::json!({ "bound_gap": open }),
            receipt.clone(),
        ),
        (
            "verify bound_gap names another gap",
            serde_json::json!({ "bound_gap": other_gap }),
            receipt.clone(),
        ),
        (
            "receipt omits bound_gap",
            verify.clone(),
            serde_json::json!({}),
        ),
        (
            "receipt bound_gap differs from the verify closure",
            verify.clone(),
            serde_json::json!({ "bound_gap": edited }),
        ),
    ] {
        if validate_gap_bound_receipt_closure(true, gap, &verify, &receipt).is_ok() {
            return Err(format!("{label}: a gap-bound receipt was accepted"));
        }
    }
    Ok(())
}

fn refusal_fixture(reason: &str, recorded_unix_ms: u64) -> RepairAttemptAfterRefusal {
    RepairAttemptAfterRefusal {
        reason: reason.to_string(),
        repository_head: None,
        recorded_unix_ms,
    }
}

/// The retry budget and the capped history are separate bounds: the
/// budget trips at exactly the fifth refusal, while the history keeps only
/// the newest entries without letting the count fall behind.
#[test]
fn refusal_budget_trips_at_the_fifth_refusal_and_history_drops_the_oldest() -> Result<(), String> {
    let root = test_root("refusal-budget-cap")?;
    let mut manifest = sample_manifest(&root)?;
    let budget = REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET;
    for n in 1..budget {
        push_after_refusal(
            &mut manifest,
            refusal_fixture(&format!("r{n}"), u64::from(n)),
        );
    }
    if after_refusal_budget_exhausted(&manifest) {
        return Err(format!("budget exhausted early at {}", budget - 1));
    }
    push_after_refusal(&mut manifest, refusal_fixture("r5", 5));
    if !after_refusal_budget_exhausted(&manifest) {
        return Err("budget did not trip at the budgeted refusal".to_string());
    }
    for n in (budget + 1)..=10 {
        push_after_refusal(
            &mut manifest,
            refusal_fixture(&format!("r{n}"), u64::from(n)),
        );
    }
    let reasons = manifest
        .after_refusal_history
        .iter()
        .map(|refusal| refusal.reason.as_str())
        .collect::<Vec<_>>();
    let last = manifest
        .last_after_refusal
        .as_ref()
        .map(|refusal| refusal.reason.as_str());
    let expected = ["r3", "r4", "r5", "r6", "r7", "r8", "r9", "r10"];
    if manifest.after_refusal_count != 10
        || reasons != expected
        || reasons.len() != REPAIR_ATTEMPT_REFUSAL_HISTORY_MAX
        || last != Some("r10")
    {
        return Err(format!(
            "capped history wrong: count {} {reasons:?} last {last:?}",
            manifest.after_refusal_count
        ));
    }
    validate_manifest(&manifest)?;
    // Single-change negative control: a history longer than the cap is
    // rejected by the same validator that accepted the capped one.
    manifest
        .after_refusal_history
        .insert(0, refusal_fixture("overflow", 0));
    if validate_manifest(&manifest).is_ok() {
        return Err("an over-cap refusal history was accepted".to_string());
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// A refusal reason is trimmed, left alone at the byte bound, and cut on a
/// character boundary one byte past it.
#[test]
fn bounded_refusal_reason_cuts_on_a_character_boundary_only_past_the_bound() -> Result<(), String> {
    if bounded_refusal_reason("  spaced out \n") != "spaced out" {
        return Err("reason was not trimmed".to_string());
    }
    // The 4096-byte bound is pinned literally, not through the constant.
    let exact = "a".repeat(4096);
    if bounded_refusal_reason(&exact) != exact {
        return Err("a reason at the bound was altered".to_string());
    }
    let over = "a".repeat(4097);
    let cut = bounded_refusal_reason(&over);
    if cut != format!("{} [truncated]", "a".repeat(4096)) {
        return Err(format!("over-bound reason cut wrong: {} bytes", cut.len()));
    }
    // 'é' is two bytes; the bound lands inside the last one.
    let multibyte = format!("{}é", "a".repeat(4095));
    let cut = bounded_refusal_reason(&multibyte);
    let expected = format!("{} [truncated]", "a".repeat(4095));
    if cut != expected {
        return Err(format!(
            "multibyte cut was not on a boundary: {} bytes",
            cut.len()
        ));
    }
    Ok(())
}

/// Each verdict status maps to its own durable state, and a non-current
/// after phase is always stale whatever the verdict says.
#[test]
fn finish_state_follows_verdict_status_and_currentness() -> Result<(), String> {
    use crate::edit_cage::EditCageVerdictStatus as Status;
    let root = test_root("finish-state")?;
    let manifest = sample_manifest(&root)?;
    let after_with = |current: bool, status: Status| RepairAttemptAfter {
        attempt_id: manifest.repair_attempt_id.clone(),
        repository_head: manifest.repository_head.clone(),
        delta_sha256: String::new(),
        delta_binding: None,
        receipt_projection_predecessor: None,
        focused_result: None,
        packet_sha256: String::new(),
        line_ending_only_paths: Vec::new(),
        current,
        verdict: crate::edit_cage::EditCageVerdict {
            status,
            changed_paths: Vec::new(),
            violations: Vec::new(),
        },
    };
    let cases = [
        (true, Status::Compliant, RepairAttemptState::ReadyToFinish),
        (true, Status::Violated, RepairAttemptState::Failed),
        (true, Status::Incomparable, RepairAttemptState::Incomparable),
        (false, Status::Compliant, RepairAttemptState::Stale),
        (false, Status::Violated, RepairAttemptState::Stale),
        (false, Status::Incomparable, RepairAttemptState::Stale),
    ];
    for (current, status, expected) in cases {
        let got = repair_attempt_state_for_finish(&after_with(current, status));
        if got != expected {
            return Err(format!(
                "current {current} {status:?}: expected {expected:?}, got {got:?}"
            ));
        }
    }
    let _ = std::fs::remove_dir_all(&root);
    Ok(())
}

/// Only Cargo manifests, the workspace lockfile and the root config feed
/// the analysis input identity; near-miss names do not.
#[test]
fn analysis_input_paths_are_exact_file_names() -> Result<(), String> {
    for path in [
        crate::config::CONFIG_FILE_NAME,
        "Cargo.toml",
        "crates/a/Cargo.toml",
        CARGO_WORKSPACE_LOCKFILE,
        "nested/Cargo.lock",
    ] {
        if !is_analysis_input_path(path) {
            return Err(format!("{path} should be an input"));
        }
    }
    for path in [
        "Cargo.toml.bak",
        "crates/a/MyCargo.toml",
        "crates/a/src/lib.rs",
        "docs/ripr.toml",
        "Cargo.toml/readme.md",
    ] {
        if is_analysis_input_path(path) {
            return Err(format!("{path} should not be an input"));
        }
    }
    Ok(())
}

/// The before phase records an absolute root and one fixed follow-up command.
/// A manifest that says anything else is not one it wrote, even when its
/// commitment matches (#17514).
#[test]
fn manifest_with_another_root_spelling_or_follow_up_is_refused() -> Result<(), String> {
    for store_path in [None, Some(Path::new("target/ripr/alt-attempts"))] {
        let root = test_repo_root("recorded-follow-up")?;
        let source = root.join("before.json");
        std::fs::write(&source, "{}").map_err(|error| error.to_string())?;
        for suffix in [
            None,
            Some(crate::agent::PYTHON_REPAIR_AUTHORIZATION_SUFFIX),
            Some(crate::app::focused_run::PROPOSAL_FOCUSED_RESULT_FLAG),
        ] {
            let published = begin_repair_attempt_with(BeginRepairAttemptOptions {
                root: &root,
                root_argument: &root,
                seam_id: "seam:sample",
                sources: &[BeforeArtifactSource {
                    role: "before_snapshot",
                    path: &source,
                }],
                expected_repository_head: None,
                next_command_suffix: suffix,
                store: store_path,
            })?;
            let store = resolve_store(&root, store_path, RepairAttemptStoreAccess::Prepare)?;
            let check = |edit: &dyn Fn(&mut RepairAttemptManifest)| -> Result<(), String> {
                let mut manifest = published.manifest.clone();
                edit(&mut manifest);
                let commitment = published
                    .manifest_path
                    .with_file_name(REPAIR_ATTEMPT_COMMITMENT);
                std::fs::write(
                    &commitment,
                    sha256_bytes(&manifest_before_bytes(&manifest)?),
                )
                .map_err(|error| error.to_string())?;
                validate_manifest_at(&store, &published.manifest_path, &manifest)
            };
            check(&|_| {}).map_err(|error| format!("{suffix:?} refused: {error}"))?;
            let command = published.manifest.next_command.clone();
            for changed in [
                "ripr status".to_string(),
                format!("{command} --json"),
                command.replacen("ripr ", "ripr  ", 1),
                command.replacen(&root.display().to_string(), ".", 1),
                command.replacen("--root ", "--root /elsewhere ", 1),
            ] {
                let refusal = check(&|manifest| manifest.next_command = changed.clone());
                assert!(
                    refusal
                        .as_ref()
                        .is_err_and(|error| error.contains("next command differs")),
                    "{changed}: {refusal:?}"
                );
            }
            let refusal = check(&|manifest| manifest.root = ".".to_string());
            assert!(
                refusal
                    .as_ref()
                    .is_err_and(|error| error.contains("not an absolute path")),
                "{refusal:?}"
            );
        }
        std::fs::remove_dir_all(&root).map_err(|error| error.to_string())?;
    }
    Ok(())
}
