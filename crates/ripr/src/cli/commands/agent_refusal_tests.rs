#![cfg(not(ripr_lib_test_skip = "cli"))]
//! Regression pins for the `ripr agent` adapter's refusal classification,
//! recovery narration and argument-validation errors. These helper-boundary
//! pins supplement the real adapter process tests in `tests/cli_smoke.rs`.

use super::super::tests::{args, unique_command_test_dir};
use super::*;
use crate::agent::artifact::{ComparablePairError, GapClosureError};
use crate::app::repair_attempt::{
    REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET, RepairAttemptId, ResolvedRepairAttempt,
};
use crate::edit_cage::{CagePathRule, EditCagePolicy};

fn sample_attempt() -> Result<ResolvedRepairAttempt, String> {
    Ok(ResolvedRepairAttempt {
        attempt_id: RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567".to_string())?,
        seam_id: "seam:sample".to_string(),
        repository_head: "abc123".to_string(),
        manifest_path: PathBuf::from("attempt.json"),
        before_snapshot_path: PathBuf::from("before.json"),
        packet_path: PathBuf::from("packet.json"),
        gap_base: None,
        gap_base_commit: None,
    })
}

fn sample_policy(inline_test_module_target: bool) -> Result<EditCagePolicy, String> {
    let target = CagePathRule::exact("src/lib.rs")?;
    Ok(EditCagePolicy {
        selected_target: target.clone(),
        allowed_edit_surface: vec![target],
        forbidden_paths: Vec::new(),
        expected_operational_writes: Vec::new(),
        ignored_build_output: None,
        untracked_build_lockfile: None,
        inline_test_module_target,
        external_test_file_target: false,
        declared_cargo_test_target: false,
        new_test_proposal: None,
    })
}

fn require_contains(haystack: &str, fragments: &[&str]) -> Result<(), String> {
    for fragment in fragments {
        if !haystack.contains(fragment) {
            return Err(format!("expected `{fragment}` in:\n{haystack}"));
        }
    }
    Ok(())
}

#[test]
fn verify_typed_refusal_classifier_matches_only_whole_or_leading_clauses() {
    assert!(matches!(
        classify_incomparable_pair_error(ComparablePairError::InputDrift),
        AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::InputDrift,
            ..
        }
    ));
    assert!(matches!(
        classify_verify_movement_error(
            crate::agent::artifact::AgentVerifyMovementError::NoMovement {
                head: "abc1234".to_string(),
            },
        ),
        AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::NoMovement,
            ..
        }
    ));
    assert!(matches!(
        classify_gap_binding_error(GapClosureError::Binding(format!(
            "{}: gap `g` is still open",
            crate::agent::artifact::GAP_BINDING_REFUSAL_PREFIX
        ))),
        AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::GapBinding,
            ..
        }
    ));
    assert!(matches!(
        classify_incomparable_pair_error(ComparablePairError::Other(
            "repository heads differ".to_string()
        )),
        AgentVerifyError::Operational(_)
    ));
    // #14021: the movement classifier is producer-typed — the producer
    // carries exactly the NoMovement variant, so no movement error classifies
    // as operational through this path anymore.
    let operational_shape = AgentVerifyError::Operational(
        "agent verify could not read after artifact at /tmp/x".to_string(),
    );
    assert_eq!(operational_shape.into_command_error().exit_code(), 2);
}

#[test]
fn verify_exit_class_follows_refusal_kind_not_reworded_message() {
    let operational = AgentVerifyError::Operational("failed to read snapshot".to_string());
    assert_eq!(operational.into_command_error().exit_code(), 2);

    let reworded = AgentVerifyError::Refusal {
        kind: AgentVerifyRefusalKind::NoMovement,
        message: "custom prose that omits the historical prefix entirely".to_string(),
    };
    assert_eq!(reworded.into_command_error().exit_code(), 3);
}

#[test]
fn verify_refusal_class_follows_producer_type_not_message_text() {
    // Typed drift classifies as a refusal whatever the producer text says.
    let drift = classify_incomparable_pair_error(ComparablePairError::InputDrift);
    assert!(matches!(
        &drift,
        AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::InputDrift,
            ..
        }
    ));
    assert_eq!(
        drift.message(),
        "agent verify artifacts are incomparable: analysis input identities differ"
    );
    // An operational incomparability whose text equals the old drift prose is
    // still operational: only the typed variant is a refusal.
    let lookalike = classify_incomparable_pair_error(ComparablePairError::Other(
        "analysis input identities differ".to_string(),
    ));
    assert!(matches!(lookalike, AgentVerifyError::Operational(_)));
    assert_eq!(lookalike.into_command_error().exit_code(), 2);

    // Typed gap binding is a refusal even when its text omits the prefix.
    let binding =
        classify_gap_binding_error(GapClosureError::Binding("reworded gap prose".to_string()));
    assert!(matches!(
        &binding,
        AgentVerifyError::Refusal {
            kind: AgentVerifyRefusalKind::GapBinding,
            ..
        }
    ));
    assert_eq!(binding.message(), "reworded gap prose");
    assert_eq!(binding.into_command_error().exit_code(), 3);
    // An operational gap error that starts with the refusal prefix is not
    // promoted to a refusal.
    let lookalike = classify_gap_binding_error(GapClosureError::Operational(format!(
        "{}: but operational",
        crate::agent::artifact::GAP_BINDING_REFUSAL_PREFIX
    )));
    assert!(matches!(lookalike, AgentVerifyError::Operational(_)));
    assert_eq!(lookalike.into_command_error().exit_code(), 2);
}

#[test]
fn after_refusal_reason_preserves_narration_case_and_lines() {
    assert_eq!(
        after_refusal_reason("  refused here.  ", &[]),
        "refused here."
    );
    let narration = vec![
        "attempt `a` stays open.".to_string(),
        "   ".to_string(),
        String::new(),
        "to recover: rerun.".to_string(),
    ];
    assert_eq!(
        after_refusal_reason("refused here.", &narration),
        "refused here.\nattempt `a` stays open.\nto recover: rerun."
    );
}

#[test]
fn after_refusal_json_is_one_versioned_document_with_trimmed_error() -> Result<(), String> {
    let narration = vec!["line one".to_string(), "line two".to_string()];
    let rendered = render_repair_after_refusal_json("att-1", "  not allowed\n", &narration)?;
    if !rendered.ends_with("}\n") {
        return Err(format!("document must end with a newline: {rendered:?}"));
    }
    let value: serde_json::Value =
        serde_json::from_str(&rendered).map_err(|error| error.to_string())?;
    assert_eq!(value["schema_version"], REPAIR_AFTER_REFUSAL_SCHEMA_VERSION);
    assert_eq!(value["kind"], "repair_after_refusal");
    assert_eq!(value["attempt_id"], "att-1");
    assert_eq!(value["error"], "not allowed");
    assert_eq!(
        value["narration"],
        serde_json::json!(["line one", "line two"])
    );
    Ok(())
}

#[test]
fn short_head_truncates_long_heads_and_keeps_short_or_unsliceable_ones() {
    assert_eq!(short_head("0123456789abcdef"), "0123456789ab");
    assert_eq!(short_head("0123456789ab"), "0123456789ab");
    assert_eq!(short_head("abc"), "abc");
    assert_eq!(short_head(""), "");
    // A multi-byte character straddling byte 12 cannot be sliced: the whole
    // head is returned rather than panicking.
    let straddling = "01234567890\u{e9}tail";
    assert_eq!(short_head(straddling), straddling);
}

#[test]
fn agent_start_out_dir_anchors_relative_dirs_at_root_only() {
    let root = Path::new("some-root");
    assert_eq!(
        resolve_agent_start_out_dir(root, Path::new("out")),
        Path::new("some-root").join("out")
    );
    let absolute = std::env::temp_dir().join("ripr-start-out");
    assert_eq!(resolve_agent_start_out_dir(root, &absolute), absolute);
}

#[test]
fn repair_after_retry_budget_lines_name_the_spent_budget_and_new_attempt_route()
-> Result<(), String> {
    let attempt = sample_attempt()?;
    let lines = repair_after_retry_budget_lines(Path::new("some-checkout"), None, &attempt, 5);
    if lines.len() != 3 {
        return Err(format!("expected cause, inspect, recover lines: {lines:?}"));
    }
    require_contains(
        &lines[0],
        &[
            "recorded 5 after-phase refusals",
            &format!("{REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET}-refusal retry budget"),
            "did not run again",
        ],
    )?;
    require_contains(
        &lines[1],
        &["ripr agent status", "--attempt", "repair-attempt-"],
    )?;
    require_contains(
        &lines[2],
        &["to recover:", "--seam-id", "seam:sample", "--phase before"],
    )?;
    if lines.iter().any(|line| line.contains("--phase after")) {
        return Err(format!("a spent budget must not advise a retry: {lines:?}"));
    }
    Ok(())
}

/// #15266 item 2: an after phase run before any edit still counts toward the
/// budget, but its narration must not speak of edits that are not in place.
#[test]
fn no_movement_lines_without_an_edit_do_not_blame_edits_or_the_discriminator() -> Result<(), String>
{
    let attempt = sample_attempt()?;
    let policy = sample_policy(false)?;
    let root = Path::new("some-checkout");
    let lines_at = |prior: u32, edit: RefusedEdit| {
        repair_after_no_movement_lines(root, None, &attempt, &policy, prior, edit)
    };

    for prior in [1, REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET - 1] {
        let lines = lines_at(prior, RefusedEdit::NoneMade);
        if lines.iter().any(|line| {
            line.contains("discriminator may be wrong")
                || line.contains("earlier edits")
                || line.contains("failed edits")
        }) {
            return Err(format!(
                "no edit is in place, so none can be blamed: {lines:?}"
            ));
        }
        // An edit refused earlier in this attempt may have been reverted. The
        // check reads the present state only, so the text must not claim that
        // nothing was ever edited.
        if lines.iter().any(|line| {
            line.contains("nothing was edited") || line.contains("nothing has been edited")
        }) {
            return Err(format!("the text claims an edit history: {lines:?}"));
        }
        // The same refusal after a judged edit keeps its wording.
        let judged = lines_at(prior, RefusedEdit::Judged);
        if !judged
            .iter()
            .any(|line| line.contains("earlier edits") || line.contains("failed edits"))
        {
            return Err(format!("a judged edit keeps its wording: {judged:?}"));
        }
        assert_eq!(lines.len(), judged.len(), "{lines:?}");
    }

    let repeated = lines_at(1, RefusedEdit::NoneMade);
    require_contains(
        &repeated[1],
        &[
            "after-phase refusal 2 of the 5-refusal retry budget",
            "the repository is as the before phase left it",
            "Make the edit first",
        ],
    )?;
    let spent = lines_at(
        REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET - 1,
        RefusedEdit::NoneMade,
    );
    require_contains(
        &spent[1],
        &[
            "the repository is as the before phase left it",
            "--seam-id",
            "--phase before",
            "make the test edit before running its after phase",
        ],
    )?;
    // The first refusal is the same either way: no budget talk yet.
    assert_eq!(
        lines_at(0, RefusedEdit::NoneMade),
        lines_at(0, RefusedEdit::Judged)
    );
    Ok(())
}

#[test]
fn repair_after_no_movement_lines_advise_retry_until_the_budget_is_spent() -> Result<(), String> {
    let attempt = sample_attempt()?;
    let policy = sample_policy(false)?;
    let root = Path::new("some-checkout");

    let first =
        repair_after_no_movement_lines(root, None, &attempt, &policy, 0, RefusedEdit::Judged);
    assert_eq!(first.len(), 3, "{first:?}");
    require_contains(&first[0], &["remains `awaiting_edit`"])?;
    require_contains(
        &first[1],
        &[
            "to recover: make the focused test edit in `src/lib.rs`",
            "leave production code unchanged",
            "rerun the after phase",
        ],
    )?;
    require_contains(&first[2], &["ripr agent status", "--attempt"])?;
    if first.iter().any(|line| line.contains("retry budget")) {
        return Err(format!(
            "first refusal must not warn about budget: {first:?}"
        ));
    }

    let repeated =
        repair_after_no_movement_lines(root, None, &attempt, &policy, 1, RefusedEdit::Judged);
    assert_eq!(repeated.len(), 4, "{repeated:?}");
    require_contains(
        &repeated[1],
        &[
            "after-phase refusal 2 of the 5-refusal retry budget",
            "discriminator may be wrong",
        ],
    )?;

    let inline = repair_after_no_movement_lines(
        root,
        None,
        &attempt,
        &sample_policy(true)?,
        0,
        RefusedEdit::Judged,
    );
    require_contains(
        &inline[1],
        &[
            "add new test functions inside the existing `#[cfg(test)]` module of `src/lib.rs`",
            "existing tests unchanged",
        ],
    )?;

    let spent = repair_after_no_movement_lines(
        root,
        None,
        &attempt,
        &policy,
        REPAIR_ATTEMPT_AFTER_REFUSAL_BUDGET - 1,
        RefusedEdit::Judged,
    );
    assert_eq!(spent.len(), 3, "{spent:?}");
    require_contains(
        &spent[0],
        &[
            "recorded after-phase refusal 5 and spent the 5-refusal retry budget",
            "next after phase refuses without running",
        ],
    )?;
    require_contains(&spent[1], &["--seam-id", "--phase before"])?;
    if spent.iter().any(|line| line.contains("--phase after")) {
        return Err(format!(
            "the budget-spending refusal must not advise a retry: {spent:?}"
        ));
    }
    // A saturated counter still reads as spent instead of overflowing.
    let saturated = repair_after_no_movement_lines(
        root,
        None,
        &attempt,
        &policy,
        u32::MAX,
        RefusedEdit::Judged,
    );
    require_contains(&saturated[0], &["spent the 5-refusal retry budget"])?;
    Ok(())
}

#[test]
fn before_phase_dirty_premise_refusal_names_paths_and_commit_first_recovery() -> Result<(), String>
{
    let root = dirty_production_fixture("before-refusal-safe-commit")?;
    let violations = vec!["src/lib.rs".to_string()];
    let message = crate::app::repair_attempt::seam_dirty_premise_refusal(
        "seam:sample",
        &root,
        None,
        false,
        &violations,
    );
    let _ = std::fs::remove_dir_all(&root);
    for fragment in [
        "ripr repair needs your source changes committed first",
        "Uncommitted: src/lib.rs",
        "`git commit -- src/lib.rs`",
        "--seam-id seam:sample --phase before",
        "Nothing was started.",
    ] {
        assert!(
            message.contains(fragment),
            "missing `{fragment}`: {message}"
        );
    }
    Ok(())
}

/// #14394: a start through `ripr repair <item>` is told to rerun that same
/// command; a store-located start keeps the advanced spelling, which is the
/// only one that carries `--store`.
#[test]
fn before_phase_dirty_premise_refusal_names_the_facade_rerun_for_a_facade_start()
-> Result<(), String> {
    let root = dirty_production_fixture("before-refusal-safe-facade")?;
    let violations = vec!["src/lib.rs".to_string()];
    let message = crate::app::repair_attempt::seam_dirty_premise_refusal(
        "6c0f2a8a6134d929",
        &root,
        None,
        true,
        &violations,
    );
    // The root is bound to an absolute path, so only its tail is stable.
    assert!(
        message.contains("then rerun `ripr repair 6c0f2a8a6134d929 --root ")
            && message.contains("`. A test file"),
        "{message}"
    );
    assert!(!message.contains("ripr agent repair"), "{message}");
    assert!(!message.contains("--phase before"), "{message}");

    let stored = crate::app::repair_attempt::seam_dirty_premise_refusal(
        "6c0f2a8a6134d929",
        &root,
        Some(Path::new("attempts")),
        true,
        &violations,
    );
    let _ = std::fs::remove_dir_all(&root);
    assert!(
        stored.contains("then rerun `ripr agent repair --root "),
        "{stored}"
    );
    assert!(
        stored.contains("--seam-id 6c0f2a8a6134d929 --phase before`"),
        "{stored}"
    );
    Ok(())
}

/// A direct start must not substitute the old path-commit example when Git
/// cannot verify the premise copies. No retry start is offered as a fallback.
#[test]
fn before_phase_dirty_premise_refusal_withholds_commands_when_git_is_unverified() {
    let root = unique_command_test_dir("before-refusal-unverified-commit");
    assert!(!root.exists(), "the root must not be readable Git state");
    let message = crate::app::repair_attempt::seam_dirty_premise_refusal(
        "6c0f2a8a6134d929",
        &root,
        None,
        true,
        &["src/lib.rs".to_string()],
    );
    assert!(
        message.contains("staged and working copies could not be read"),
        "{message}"
    );
    assert!(
        message.contains("--literal-pathspecs diff --cached -- src/lib.rs"),
        "{message}"
    );
    assert!(message.contains("Nothing was started."), "{message}");
    assert!(!message.contains("git commit --"), "{message}");
    assert!(
        !message.contains("ripr repair 6c0f2a8a6134d929"),
        "{message}"
    );
    assert!(!message.contains("--phase before"), "{message}");
}

/// A committed git fixture with one dirty tracked production file:
/// `src/lib.rs` differs from HEAD with a plain production change.
fn dirty_production_fixture(label: &str) -> Result<PathBuf, String> {
    let root = unique_command_test_dir(label);
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create src: {error}"))?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() -> i32 {\n    1\n}\n")
        .map_err(|error| format!("write source: {error}"))?;
    crate::testing::fixture_git::fixture_git_ok(&root, &["init"])?;
    crate::testing::fixture_git::fixture_git_ok(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    crate::testing::fixture_git::fixture_git_ok(&root, &["config", "user.name", "RIPR Test"])?;
    crate::testing::fixture_git::fixture_git_ok(&root, &["add", "."])?;
    crate::testing::fixture_git::fixture_git_ok(
        &root,
        &["commit", "--no-gpg-sign", "-m", "initial"],
    )?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn f() -> i32 {\n    1\n}\n\npub fn g() -> i32 {\n    2\n}\n",
    )
    .map_err(|error| format!("dirty source: {error}"))?;
    Ok(root)
}

/// #11458 red control: a dirty tracked production file must refuse the
/// before phase with the dirty-premise text before the seam inventory
/// loads. On the pre-fix driver the inventory/packet path answers first
/// (an unknown-seam or config error here, never the premise text), so this
/// fails until the pre-inventory preflight lands.
#[test]
fn before_phase_refuses_dirty_production_premise_before_the_seam_inventory() -> Result<(), String> {
    let root = dirty_production_fixture("before-preflight-dirty-premise")?;
    let result = (|| -> Result<(), String> {
        let seam_id = "0123456789abcdef";
        let identity =
            crate::app::repair_attempt::BeforeRepairAttemptIdentity::prepare(&root, seam_id)?;
        let options = AgentRepairOptions {
            root: root.clone(),
            root_explicit: true,
            seam_id: Some(seam_id.to_string()),
            gap_id: None,
            base: None,
            attempt_id: None,
            phase: AgentRepairPhase::Before,
            python_repair_trust: None,
            edit_authorization: crate::app::python_repair_binding::EditAuthorization {
                authorized: false,
                authority: None,
            },
            verify_authorization: crate::app::python_repair_verification::VerifyAuthorization {
                authorized: false,
                authority: None,
            },
            verify_rollback: false,
            test_result: None,
            store: None,
            json: false,
            quiet: false,
            facade_start: false,
        };
        let mut refusal = AfterPhaseRefusalContext::default();
        match run_agent_repair_phase(options, &mut refusal, Some(&identity)) {
            Err(error) => {
                require_contains(&error, &["Uncommitted: src/lib.rs", "Nothing was started."])
            }
            Ok(()) => Err("a dirty production premise must refuse the before phase".to_string()),
        }
    })();
    let _ = std::fs::remove_dir_all(&root);
    result
}

/// #16958: the gap-bound before phase answers the gap lookup before the
/// #11458 dirty-premise hold, so an id that can never start (here a stale
/// gap) gets its own refusal on a dirty tree instead of a "commit your
/// source changes" hold that a commit cannot satisfy. The hold for a gap
/// that would start is pinned by
/// `tests/python_unread_owner_result_field_repair_start.rs`.
#[test]
fn gap_before_phase_answers_a_stale_gap_before_the_dirty_premise_hold() -> Result<(), String> {
    let root = dirty_production_fixture("gap-before-preflight-dirty-premise")?;
    let result = gap_premise_exercise(&root);
    let _ = std::fs::remove_dir_all(&root);
    result
}

fn gap_premise_exercise(root: &Path) -> Result<(), String> {
    let mut refusal = AfterPhaseRefusalContext::default();
    let identity = crate::app::repair_attempt::BeforeRepairAttemptIdentity::prepare(
        root,
        "gap:0123456789abcdef",
    )?;
    match run_gap_bound_before_phase(
        root,
        "gap:0123456789abcdef",
        "HEAD",
        None,
        false,
        &mut refusal,
        &identity,
    ) {
        Err(error) if error.contains("Uncommitted: src/lib.rs") => Err(format!(
            "a stale gap must not be held for a commit that cannot start it: {error}"
        )),
        Err(error) => require_contains(
            &error,
            &["names no current", "No repair attempt was started."],
        ),
        Ok(()) => Err("a stale gap id must refuse the gap start".to_string()),
    }
}

#[test]
fn seam_id_translation_passes_plain_ids_through_without_resolving() -> Result<(), String> {
    // A plain structured seam id has no namespace marker, so it must reach
    // the packet-owned not-found refusal untouched, even for a root that
    // does not exist.
    let translated =
        translate_agent_repair_seam_id(Path::new("target/ripr/no-such-root"), "f3c9e4d21a0b7c88")
            .map_err(|error| format!("{error:?}"))?;
    assert_eq!(translated, "f3c9e4d21a0b7c88");
    Ok(())
}

#[test]
fn unknown_seam_hint_falls_back_to_the_pilot_listing_for_other_shapes() {
    let hint = unknown_seam_id_hint(Path::new("some-checkout"), "f3c9e4d21a0b7c88");
    assert!(hint.starts_with("Run `ripr pilot --root "), "{hint}");
    assert!(hint.contains("current repair IDs"), "{hint}");
    assert!(!hint.contains("finding ID"), "{hint}");
}

#[test]
fn policy_omitted_hint_routes_to_the_brief_not_a_relisting() {
    let hint = policy_omitted_seam_hint(Path::new("some-checkout"), "seam one");
    assert!(
        hint.contains("ripr agent brief --root") && hint.contains("--json"),
        "{hint}"
    );
    let quoted_seam = if cfg!(windows) {
        "\"seam one\""
    } else {
        "'seam one'"
    };
    assert!(
        hint.contains(quoted_seam),
        "seam id must be shell-quoted: {hint}"
    );
    assert!(
        hint.contains("re-listing cannot change this policy decision"),
        "{hint}"
    );
}

#[test]
fn agent_receipt_refuses_a_missing_root_with_failure() {
    let result = agent(&args(&[
        "receipt",
        "--root",
        "target/ripr/missing-agent-refusal-root",
        "--verify-json",
        "agent-verify.json",
        "--seam-id",
        "seam-a",
        "--json",
    ]));
    assert!(
        matches!(
            &result,
            Err(CommandError::Failure(message))
                if message.contains("is not a directory")
                    && message.contains("target/ripr/missing-agent-refusal-root")
        ),
        "{result:?}"
    );
}

/// `agent verify` has no up-front root check: a missing root fails closed
/// at snapshot-path validation, before either snapshot is read.
#[test]
fn agent_verify_refuses_a_missing_root_before_reading_snapshots() {
    let result = agent(&args(&[
        "verify",
        "--root",
        "target/ripr/missing-agent-refusal-root",
        "--before",
        "before.json",
        "--after",
        "after.json",
        "--json",
    ]));
    assert!(
        matches!(
            &result,
            Err(CommandError::Failure(message))
                if message.contains("agent verify root")
                    && message.contains("cannot be resolved (not found)")
                    && message.contains("target/ripr/missing-agent-refusal-root")
        ),
        "{result:?}"
    );
}

#[test]
fn agent_verify_execute_refuses_a_missing_root_as_failure_not_decision() {
    // The unusable-root disposition is printed on stdout, but the exit stays
    // the operational failure code: the command could not complete.
    let result = agent(&args(&[
        "verify-execute",
        "--root",
        "target/ripr/missing-agent-verify-execute-root",
        "--packet",
        "packet.json",
        "--result-json",
        "result.json",
        "--json",
    ]));
    assert!(
        matches!(
            &result,
            Err(CommandError::Failure(message)) if message.contains("is not a directory")
        ),
        "{result:?}"
    );
    if let Err(error) = result {
        assert_eq!(error.exit_code(), 2);
    }
}

#[test]
fn agent_status_refuses_a_malformed_attempt_id_before_reading_artifacts() -> Result<(), String> {
    let root = unique_command_test_dir("agent-status-bad-attempt");
    std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
    let result = agent(&args(&[
        "status",
        "--root",
        &root.display().to_string(),
        "--attempt",
        "not-a-repair-attempt-id",
        "--json",
    ]));
    let _ = std::fs::remove_dir_all(&root);
    match result {
        Err(CommandError::Failure(message)) if message.starts_with("agent status --attempt: ") => {
            Ok(())
        }
        other => Err(format!("expected a malformed-id failure, got {other:?}")),
    }
}

#[test]
fn agent_status_accepts_an_out_dir_that_names_the_default_workflow_dir() -> Result<(), String> {
    let root = unique_command_test_dir("agent-status-default-out");
    std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
    let default_out = agent(&args(&[
        "status",
        "--root",
        &root.display().to_string(),
        "--out",
        "target/ripr/workflow",
        "--json",
    ]));
    let elsewhere = agent(&args(&[
        "status",
        "--root",
        &root.display().to_string(),
        "--out",
        "elsewhere",
        "--json",
    ]));
    let _ = std::fs::remove_dir_all(&root);
    assert_eq!(default_out, Ok(()));
    match elsewhere {
        Err(CommandError::Failure(message))
            if message.contains("agent status --out elsewhere is not supported") =>
        {
            Ok(())
        }
        other => Err(format!("a foreign --out must fail closed, got {other:?}")),
    }
}

#[test]
fn agent_receipt_with_an_unknown_attempt_refuses_before_reading_the_verify_json()
-> Result<(), String> {
    let root = unique_command_test_dir("agent-receipt-unknown-attempt");
    std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
    let result = agent(&args(&[
        "receipt",
        "--root",
        &root.display().to_string(),
        "--verify-json",
        &root.join("agent-verify.json").display().to_string(),
        "--seam-id",
        "seam-a",
        "--attempt",
        "repair-attempt-0123456789abcdef01234567",
        "--json",
    ]));
    let _ = std::fs::remove_dir_all(&root);
    match result {
        Err(CommandError::Failure(message))
            if message.starts_with(
                "repair attempt manifest not found for repair-attempt-0123456789abcdef01234567 at ",
            ) && !message.contains("agent-verify.json") =>
        {
            Ok(())
        }
        other => Err(format!(
            "attempt binding must refuse before the verify read: {other:?}"
        )),
    }
}

#[test]
fn agent_receipt_with_a_malformed_attempt_id_is_a_failure() -> Result<(), String> {
    let root = unique_command_test_dir("agent-receipt-bad-attempt");
    std::fs::create_dir_all(&root).map_err(|error| format!("create temp root: {error}"))?;
    let result = agent(&args(&[
        "receipt",
        "--root",
        &root.display().to_string(),
        "--verify-json",
        "agent-verify.json",
        "--seam-id",
        "seam-a",
        "--attempt",
        "nope",
        "--json",
    ]));
    let _ = std::fs::remove_dir_all(&root);
    match result {
        Err(CommandError::Failure(message))
            if message.starts_with("repair attempt ID must start with `repair-attempt-`") =>
        {
            Ok(())
        }
        other => Err(format!("expected a failure, got {other:?}")),
    }
}

#[test]
fn json_brief_with_a_missing_root_answers_with_the_root_unusable_envelope() {
    let result = agent(&args(&[
        "brief",
        "--root",
        "target/ripr/missing-agent-brief-json-root",
        "--diff",
        "change.diff",
        "--json",
    ]));
    assert!(
        matches!(
            &result,
            Err(CommandError::Failure(message)) if message.contains("is not a directory")
        ),
        "{result:?}"
    );
}

#[test]
fn agent_packet_unknown_seam_is_a_decision_not_a_failure() -> Result<(), String> {
    let root = unique_command_test_dir("agent-packet-unknown-seam");
    std::fs::create_dir_all(root.join("src")).map_err(|error| format!("create src: {error}"))?;
    std::fs::write(
        root.join("Cargo.toml"),
        "[package]\nname = \"unknown_seam_fixture\"\nversion = \"0.1.0\"\nedition = \"2024\"\n",
    )
    .map_err(|error| format!("write manifest: {error}"))?;
    std::fs::write(root.join("src/lib.rs"), "pub fn one() -> i32 {\n    1\n}\n")
        .map_err(|error| format!("write source: {error}"))?;
    let result = agent(&args(&[
        "packet",
        "--root",
        &root.display().to_string(),
        "--seam-id",
        "0000000000000000",
        "--json",
    ]));
    let _ = std::fs::remove_dir_all(&root);
    match result {
        Err(CommandError::Decision(message)) if message.contains("0000000000000000") => Ok(()),
        other => Err(format!("an unknown seam id must be a decision: {other:?}")),
    }
}

/// The cross-namespace seam-id gate: only `probe:`/`repo-probe:`/`gap:` ids and
/// a `file:line` location (non-empty file, positive decimal line) are
/// translated; everything else reaches normal seam lookup untouched.
#[test]
fn cross_namespace_seam_id_recognizes_only_translatable_shapes() {
    for translated in [
        "probe:abc",
        "repo-probe:abc",
        "gap:abc",
        "src/lib.rs:12",
        "a:1",
    ] {
        assert!(
            names_cross_namespace_id(translated),
            "{translated} must be translated"
        );
    }
    for passthrough in [
        "f3c9e4d21a0b7c88",
        "seam:sample",
        "src/lib.rs:0",
        "src/lib.rs:000",
        ":12",
        "src/lib.rs:",
        "src/lib.rs:1x",
        "src/lib.rs:-1",
        "",
    ] {
        assert!(
            !names_cross_namespace_id(passthrough),
            "{passthrough:?} must pass through untouched"
        );
    }
}

/// `agent status --out` lexical equality is only sound when no `..` follows a
/// symlink (#10624): the helper must flag a symlink popped by `..` and stay
/// quiet for real directories and for `.` segments.
#[cfg(unix)]
#[test]
fn parent_dir_follows_symlink_flags_only_a_symlink_before_dotdot() -> Result<(), String> {
    let root = unique_command_test_dir("parent-dir-symlink");
    let real = root.join("real");
    std::fs::create_dir_all(real.join("sub")).map_err(|error| format!("create dirs: {error}"))?;
    // The link targets a nested directory, so filesystem `link/..` (root/real)
    // differs from the lexical `link/..` (root): the case the guard exists for.
    std::os::unix::fs::symlink(real.join("sub"), root.join("link"))
        .map_err(|error| format!("create symlink: {error}"))?;
    let fs_parent = std::fs::canonicalize(root.join("link/.."))
        .map_err(|error| format!("canonicalize link/..: {error}"))?;
    let lexical_parent =
        std::fs::canonicalize(&root).map_err(|error| format!("canonicalize root: {error}"))?;
    if fs_parent == lexical_parent {
        return Err("fixture must make filesystem and lexical `..` differ".to_string());
    }

    let through_symlink = parent_dir_follows_symlink(&root.join("link/../x"));
    let through_real_dir = parent_dir_follows_symlink(&root.join("real/sub/../x"));
    let curdir_only = parent_dir_follows_symlink(&root.join("./real/./sub"));
    let symlink_leaf_no_dotdot = parent_dir_follows_symlink(&root.join("link/sub"));
    let leading_relative_dotdot = parent_dir_follows_symlink(Path::new("../x"));
    let _ = std::fs::remove_dir_all(&root);

    assert!(through_symlink, "`link/..` must be flagged");
    assert!(!through_real_dir, "`real/sub/..` is a real directory");
    assert!(!curdir_only, "`.` segments are lexically exact");
    assert!(!symlink_leaf_no_dotdot, "a symlink without `..` is exact");
    assert!(
        leading_relative_dotdot,
        "an unprovable leading `..` is flagged"
    );
    Ok(())
}

#[test]
fn no_movement_class_travels_with_the_variant_not_the_message() {
    // #14021: a reworded no-movement message must not be able to flip the
    // class. The producer-typed classifier mints the refusal from
    // `AgentVerifyMovementError`, and the same rendered text without the
    // type does not.
    let typed = classify_verify_movement_error(
        crate::agent::artifact::AgentVerifyMovementError::NoMovement {
            head: "aaaaaaa".to_string(),
        },
    );
    let rendered = typed.to_string();
    assert!(
        rendered.starts_with("agent verify no repository movement"),
        "user-visible message keeps its shape: {rendered}"
    );
    assert!(
        matches!(
            typed,
            AgentVerifyError::Refusal {
                kind: AgentVerifyRefusalKind::NoMovement,
                ..
            }
        ),
        "the class rides on the producer's variant, not the prose"
    );
    // A refusal with deliberately reworded prose keeps the class: the exit
    // mapping reads `kind`, so a future reword of the rendered message cannot
    // flip the exit code.
    let reworded_but_typed = AgentVerifyError::Refusal {
        kind: AgentVerifyRefusalKind::NoMovement,
        message: "custom prose that omits the historical prefix entirely".to_string(),
    };
    assert_eq!(reworded_but_typed.into_command_error().exit_code(), 3);
    // The identical rendered text without the typed class is operational:
    // message text alone must not mint the refusal class.
    let same_text_untyped = AgentVerifyError::Operational(rendered.clone());
    // Both render identically for the user; only the class differs.
    assert_eq!(same_text_untyped.to_string(), rendered);
    assert_eq!(same_text_untyped.into_command_error().exit_code(), 2);
}
