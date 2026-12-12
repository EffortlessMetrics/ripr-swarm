use super::gap_bound_rejected_attempt_message as rejected;
#[cfg(all(
    feature = "lang-go",
    any(target_os = "linux", target_os = "macos"),
    any(target_arch = "x86_64", target_arch = "aarch64", target_arch = "x86")
))]
#[path = "agent_go_focused_tests.rs"]
mod go_focused;
use crate::edit_cage::EditCageVerdictStatus as Status;

/// #14271 review: the `ripr repair` facade has no `--store`, so the
/// ask-again pointer is offered only for a default-store attempt; a
/// custom-store line keeps the withheld wording.
#[test]
fn refused_edit_ask_again_pointer_is_withheld_for_a_custom_store() {
    let root = std::path::Path::new("repo");
    let line = |store: &str| {
        format!(
            "to recover: {}, set your test edit aside (for example `git stash`), run `ripr agent repair --root repo --seam s{store} --phase before` while the gap still exists, restore the test edit (`git stash pop`), then run the new --attempt command it prints.",
            super::UNDO_REFUSED_CHANGES
        )
    };
    let default_store = super::start_recipe_undecided(root, &line(""));
    assert!(
        default_store.contains("`ripr repair --root"),
        "{default_store}"
    );
    let custom = line(" --store /tmp/attempts");
    let custom_store = super::start_recipe_undecided(root, &custom);
    assert!(
        !custom_store.contains("`ripr repair --root"),
        "{custom_store}"
    );
    assert_eq!(
        custom_store,
        crate::app::agent_status::without_start_recipe(&custom)
    );
}

/// The not-found hint for a gap-shaped id mentions `ripr check` only to
/// say what a gap id is; the instructed step is `ripr repair <gap-id>`.
#[test]
fn gap_shaped_seam_id_remedy_is_repair_not_the_explanatory_check() {
    let hint = super::unknown_seam_id_hint(std::path::Path::new("."), "gap:x");
    let remedy = crate::domain::RefusalRemedy::from_prose(&hint);
    assert!(
        remedy
            .command
            .as_deref()
            .is_some_and(|c| c.starts_with("ripr repair <gap-id> --root")),
        "{remedy:?} from {hint}"
    );
    assert!(
        !remedy.alternatives.iter().any(|c| c == "ripr check"),
        "explanatory mention leaked: {remedy:?}"
    );
}

/// A violated verdict may claim an out-of-surface edit; an incomparable
/// one never observed an edit and must not claim it.
#[test]
fn gap_bound_rejection_wording_branches_on_the_verdict() {
    let violated = rejected("a1", Status::Violated, "g1");
    assert!(
        violated.contains("edited files outside the test files"),
        "{violated}"
    );
    let incomparable = rejected("a1", Status::Incomparable, "g1");
    assert!(incomparable.contains("could not compare"), "{incomparable}");
    assert!(!incomparable.contains("edited files"), "{incomparable}");
    for text in [&violated, &incomparable] {
        assert!(
            !text.contains("violated") && !text.contains("incomparable"),
            "{text}"
        );
        assert!(text.contains("gap `g1` is not reported closed"), "{text}");
    }
}

use super::super::tests::{
    args, outcome_after_json, outcome_before_json, unique_command_test_dir,
    unique_repo_relative_test_dir,
};
use super::*;

/// #13340: a failed evidence warm leaves every seam an opaque stand-in, so
/// the agent start, packet, before-phase and snapshot loads refuse with the
/// shared `producer_failure` error and write nothing; the unarmed control
/// (separate root, so a cached healthy walk cannot answer) loads a complete
/// inventory and still starts.
#[test]
fn failed_evidence_warm_refuses_agent_seam_inventory() -> Result<(), String> {
    use crate::analysis::test_grip_evidence::WarmPanicGuard;
    let source = "pub fn discount(amount: i32, threshold: i32) -> bool { amount >= threshold }\n";
    let make_root = |name: &str| -> Result<PathBuf, String> {
        let root = unique_command_test_dir(name);
        std::fs::create_dir_all(root.join("src")).map_err(|err| format!("mkdir: {err}"))?;
        std::fs::write(root.join("src/foo.rs"), source).map_err(|err| format!("write: {err}"))?;
        Ok(root)
    };
    let config = RiprConfig::default();

    let control = make_root("agent-failed-warm-control")?;
    let healthy = complete_agent_seam_inventory(&control, &config, "agent packet")?;
    assert!(
        !healthy.classified.is_empty(),
        "fixture must classify seams"
    );
    assert!(healthy.evidence_limitations.is_empty());
    let _ = std::fs::remove_dir_all(&control);

    for point in [1u8, 2u8] {
        let root = make_root(&format!("agent-failed-warm-{point}"))?;
        let refused = {
            let _armed = WarmPanicGuard::arm(point);
            complete_agent_seam_inventory(&root, &config, "agent packet")
        };
        let Err(message) = refused else {
            return Err(format!("point {point}: a failed walk must refuse"));
        };
        assert!(message.starts_with("agent packet refused"), "{message}");
        assert!(message.contains("producer_failure"), "{message}");
        assert!(message.contains("pass-wide"), "{message}");

        let out_dir = root.join("out");
        let started = {
            let _armed = WarmPanicGuard::arm(point);
            write_agent_start(AgentStartOptions {
                root: root.clone(),
                root_explicit: true,
                seam_id: "any".to_string(),
                out_dir: out_dir.clone(),
                json: false,
            })
        };
        let Err(error) = started else {
            return Err(format!("point {point}: agent start must refuse"));
        };
        assert!(error.to_string().contains("producer_failure"), "{error}");
        assert!(!out_dir.exists(), "a refused start must write nothing");

        let snapshot_path = root.join("snapshot.json");
        let snapshot = {
            let _armed = WarmPanicGuard::arm(point);
            write_agent_repo_exposure_snapshot(&root, &snapshot_path)
        };
        let Err(snapshot_error) = snapshot else {
            return Err(format!("point {point}: the snapshot must refuse"));
        };
        assert!(
            snapshot_error.contains("producer_failure"),
            "{snapshot_error}"
        );
        assert!(!snapshot_path.exists());
        let _ = std::fs::remove_dir_all(&root);
    }
    Ok(())
}

/// #10712 review: a static-limitation seam that policy permits is not a
/// policy omission, so `agent start` must not send the caller to policy
/// inspection; a configured-off gap still is one.
#[test]
fn start_refusal_distinguishes_static_limitations_from_policy_omission() {
    use crate::analysis::seams::SeamGripClass;
    let config = RiprConfig::default();
    let policy = AgentBriefPolicy::from_config(&config);
    let root = Path::new(".");

    let limit = known_seam_start_refusal(root, "abc", SeamGripClass::Opaque, policy, None);
    assert_eq!(
        limit.check_failure_kind(),
        Some(crate::core_error::CheckFailureKind::SeamNotActionable)
    );
    let message = String::from(limit);
    assert!(message.contains("static limitation"), "{message}");
    assert!(message.contains("ripr agent packet"), "{message}");
    assert!(!message.contains("agent policy"), "{message}");
    assert!(!message.contains("configured off"), "{message}");

    let mut off = RiprConfig::default();
    off.severity.seams.weakly_gripped = crate::config::ConfigSeverity::Off;
    let omitted = known_seam_start_refusal(
        root,
        "abc",
        SeamGripClass::WeaklyGripped,
        AgentBriefPolicy::from_config(&off),
        None,
    );
    assert_eq!(
        omitted.check_failure_kind(),
        Some(crate::core_error::CheckFailureKind::SeamPolicyOmitted)
    );
    let message = String::from(omitted);
    assert!(
        message.contains("configured off for weakly_gripped seams"),
        "{message}"
    );
}
use crate::app::agent_brief::AgentBriefLine;
use crate::cli::agent::AgentBriefWorkingSet;

/// #8222: an ended-attempt refusal already carries its own
/// `ripr agent status` next step; the retained-evidence wrapper must not
/// append a second one, while a bare read failure still gets guidance.
#[test]
fn repair_attempt_input_error_does_not_duplicate_state_refusal_guidance() {
    let root = std::path::Path::new("repo");
    let id = "repair-attempt-000000000000000000000001";
    let refusal = "repair attempt x already finished. Next: `ripr agent status --root repo` reads the outcome".to_string();
    assert_eq!(
        repair_attempt_input_error(root, None, Some(id), refusal.clone()),
        refusal
    );
    let facade_refusal =
        "repair attempt x already finished. Inspect: `ripr status --attempt x --root repo`"
            .to_string();
    assert_eq!(
        repair_attempt_input_error(root, None, Some(id), facade_refusal.clone()),
        facade_refusal
    );
    assert!(
        crate::app::repair_attempt::RepairAttemptId::parse(id.to_string()).is_ok(),
        "fixture id must parse so the wrapping branch is exercised"
    );
    let read_failure = "canonicalize artifact a failed: missing".to_string();
    let wrapped = repair_attempt_input_error(root, None, Some(id), read_failure);
    assert_eq!(wrapped.matches("ripr agent status").count(), 1, "{wrapped}");
}
use crate::cli::commands_agent_support::{
    agent_brief_lines_from_diff, agent_brief_owners_for_lines, normalize_agent_brief_path,
};

/// Issue #3967: a relative `agent receipt --out` anchors at the resolved
/// `--root` instead of the paste-site working directory, so the
/// product-rendered command writes under the selected root from any
/// CWD. An absolute `--out` passes through untouched.
#[test]
fn agent_receipt_out_path_anchors_relative_out_at_root() -> Result<(), String> {
    let cwd = std::env::current_dir()
        .map_err(|err| format!("read test working directory failed: {err}"))?;
    let absolute_root = cwd.join("receipt-anchor-root");
    let anchored = resolve_agent_receipt_out_path(
        &absolute_root,
        Path::new("target/ripr/reports/agent-receipt.json"),
    )?;
    let expected = absolute_root.join("target/ripr/reports/agent-receipt.json");
    if anchored != expected {
        return Err(format!(
            "relative --out must anchor at --root: {}",
            anchored.display()
        ));
    }
    let absolute_out = cwd.join("elsewhere").join("receipt.json");
    let passthrough = resolve_agent_receipt_out_path(&absolute_root, &absolute_out)?;
    if passthrough != absolute_out {
        return Err(format!(
            "absolute --out must pass through: {}",
            passthrough.display()
        ));
    }
    let relative_root = Path::new("some-checkout");
    let anchored_relative = resolve_agent_receipt_out_path(relative_root, Path::new("out.json"))?;
    let expected_relative = cwd.join(relative_root).join("out.json");
    if anchored_relative != expected_relative {
        return Err(format!(
            "relative --out under a relative --root must resolve through the process working directory: {}",
            anchored_relative.display()
        ));
    }
    Ok(())
}

#[test]
fn agent_rejects_unknown_subcommands() {
    assert_eq!(
        agent(&args(&["unknown"])),
        Err(CommandError::Failure(
            "unknown agent subcommand \"unknown\". Accepted: start, brief, packet, card, stub, verify, verify-execute, receipt, status, review-summary, repair."
                .to_string()
        ))
    );
}

#[test]
fn agent_verify_execute_refusal_maps_to_decision_exit_code() -> Result<(), String> {
    let dir = unique_command_test_dir("agent-verify-execute-refusal");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    // A missing packet is a typed refusal (`verification_rejected_policy`),
    // printed as the stdout JSON document: the command ran successfully
    // and declined, so it maps to the decision exit code 3.
    let result = agent(&args(&[
        "verify-execute",
        "--root",
        &dir.display().to_string(),
        "--packet",
        &dir.join("missing-packet.json").display().to_string(),
        "--result-json",
        &dir.join("result.json").display().to_string(),
        "--json",
    ]));
    let Err(error) = result else {
        return Err("expected a typed refusal, got Ok".to_string());
    };
    assert!(
        matches!(
            &error,
            CommandError::Decision(message)
                if message.contains("verification_rejected_policy")
        ),
        "typed refusal must carry the Decision variant: {error:?}"
    );
    assert_eq!(error.exit_code(), 3);
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn agent_repair_failure_before_attempt_selection_stays_a_failure() {
    // A missing root refuses before the after phase selects its attempt,
    // so it is an ordinary Failure (exit code 2), not a Decision: only
    // errors after attempt selection are recorded refusals.
    assert!(matches!(
        agent(&args(&[
            "repair",
            "--root",
            "target/ripr/missing-agent-repair-root",
            "--seam-id",
            "seam-a",
            "--phase",
            "after",
        ])),
        Err(CommandError::Failure(message)) if message.contains("is not a directory")
    ));
}

#[test]
fn repair_after_commit_busy_lines_name_cause_and_retry() -> Result<(), String> {
    use crate::app::repair_attempt::{
        REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL, REPAIR_ATTEMPT_CONTENTION_TAIL, RepairAttemptId,
        ResolvedRepairAttempt,
    };

    let attempt = ResolvedRepairAttempt {
        attempt_id: RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567".to_string())?,
        seam_id: "seam:sample".to_string(),
        repository_head: "abc".to_string(),
        manifest_path: PathBuf::from("attempt.json"),
        before_snapshot_path: PathBuf::from("before.json"),
        packet_path: PathBuf::from("packet.json"),
        gap_base: None,
        gap_base_commit: None,
    };
    let root = Path::new("some-checkout");
    let id = attempt.attempt_id.as_str();
    for (tail, cause_fragment) in [
        (
            REPAIR_ATTEMPT_CONTENTION_TAIL,
            "is being finished by another process",
        ),
        (
            REPAIR_ATTEMPT_CHANGED_UNDERFOOT_TAIL,
            "changed while this after phase ran",
        ),
    ] {
        let error = format!("repair attempt {id} {tail}");
        let lines = repair_after_commit_busy_lines(root, None, &attempt, &error);
        if lines.len() != 2 {
            return Err(format!("expected cause plus recovery lines, got {lines:?}"));
        }
        if !lines[0].contains(cause_fragment) || !lines[0].contains(id) {
            return Err(format!(
                "cause line must name the outcome and attempt: {lines:?}"
            ));
        }
        if !lines[1].contains("--phase after") || !lines[1].contains(id) {
            return Err(format!(
                "recovery line must rerun this after phase: {lines:?}"
            ));
        }
    }
    Ok(())
}

/// The late trusted-surface refusal narrates like its sibling refusal
/// families (#5262): a cause line carrying the raw refusal, and a
/// `to recover:` line with the commit-first premise repair and the full
/// restart route. The narration is what `after_refusal_reason` folds into
/// the attempt record `agent status` reports.
#[test]
fn repair_after_trusted_surface_lines_name_cause_and_commit_first_recovery() -> Result<(), String> {
    use crate::app::repair_attempt::{RepairAttemptId, ResolvedRepairAttempt};

    let attempt = ResolvedRepairAttempt {
        attempt_id: RepairAttemptId::parse("repair-attempt-0123456789abcdef01234567".to_string())?,
        seam_id: "seam:sample".to_string(),
        repository_head: "abc123".to_string(),
        manifest_path: PathBuf::from("attempt.json"),
        before_snapshot_path: PathBuf::from("before.json"),
        packet_path: PathBuf::from("packet.json"),
        gap_base: None,
        gap_base_commit: None,
    };
    let root = Path::new("some-checkout");
    let error = format!(
        "repair receipt observed repository path {}: src/lib.rs",
        crate::app::repair_attempt::TRUSTED_SURFACE_REFUSAL_TAIL
    );
    let lines = repair_after_trusted_surface_recovery_lines(root, None, &attempt, &error);
    if lines.len() != 3 {
        return Err(format!(
            "expected cause, boundary, and recovery lines, got {lines:?}"
        ));
    }
    let joined = lines.join("\n");
    for fragment in [
        "src/lib.rs",
        "outside trusted edit surface",
        "to recover:",
        "git commit -- <path>",
        "--phase before",
        "abc123",
    ] {
        if !joined.contains(fragment) {
            return Err(format!("narration must name `{fragment}`:\n{joined}"));
        }
    }
    if !lines[2].starts_with("to recover:") {
        return Err(format!(
            "recovery must be the explicit to-recover line: {lines:?}"
        ));
    }
    Ok(())
}

/// Prepares and finishes one real attempt so the refusal-recording
/// dispatch is exercised against durable manifests, not mocks.
fn prepare_and_finish_sample_attempt(
    root: &Path,
    label: &str,
) -> Result<crate::app::repair_attempt::RepairAttemptManifest, String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
        edit_cage_policy_from_packet, finish_repair_attempt, write_edit_cage_baseline,
    };
    use crate::edit_cage::HeadMovement;

    let workflow = root.join("target/ripr/workflow");
    std::fs::create_dir_all(&workflow)
        .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
    let before = workflow.join(format!("before-{label}.json"));
    let packet = workflow.join(format!("packet-{label}.json"));
    let baseline = workflow.join(format!("baseline-{label}.json"));
    std::fs::write(&before, b"{}")
        .map_err(|error| format!("write {} failed: {error}", before.display()))?;
    let packet_text = serde_json::json!({
        "seam_id": "seam:sample",
        "allowed_edit_surface": ["tests/target.rs"],
        "forbidden_files": []
    })
    .to_string();
    std::fs::write(&packet, packet_text.as_bytes())
        .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
    let policy = edit_cage_policy_from_packet(&packet_text, "seam:sample")?;
    write_edit_cage_baseline(root, &baseline, &policy)?;
    let prepared = begin_repair_attempt_with(BeginRepairAttemptOptions {
        root,
        root_argument: root,
        seam_id: "seam:sample",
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
    })?;
    let test_path = root.join("tests/target.rs");
    std::fs::create_dir_all(
        test_path
            .parent()
            .ok_or_else(|| "test path has no parent".to_string())?,
    )
    .map_err(|error| format!("create tests dir failed: {error}"))?;
    std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
        .map_err(|error| format!("write {} failed: {error}", test_path.display()))?;
    let retained_packet = root.join(
        crate::app::repair_attempt::find_manifest_artifact_by_role(
            &prepared.manifest,
            "agent_packet",
        )
        .ok_or("prepared attempt has no retained agent_packet")?
        .path
        .clone(),
    );
    finish_repair_attempt(
        root,
        &prepared.manifest.repair_attempt_id,
        &retained_packet,
        HeadMovement::AdmitDescendantCommits,
    )?;
    Ok(prepared.manifest)
}

/// Initializes the minimal real repository the attempt authority needs:
/// an exact Git top-level with one committed file.
fn init_sample_repo(root: &Path) -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok as run_git;
    run_git(root, &["init"]).map_err(|error| format!("fixture git init: {error}"))?;
    run_git(root, &["config", "user.email", "ripr-test@example.invalid"])
        .map_err(|error| format!("fixture git email: {error}"))?;
    run_git(root, &["config", "user.name", "RIPR Test"])
        .map_err(|error| format!("fixture git name: {error}"))?;
    std::fs::write(root.join("README.md"), "# test\n")
        .map_err(|error| format!("write README failed: {error}"))?;
    run_git(root, &["add", "."]).map_err(|error| format!("fixture git add: {error}"))?;
    run_git(root, &["commit", "--no-gpg-sign", "-m", "initial"])
        .map_err(|error| format!("fixture git commit: {error}"))?;
    Ok(())
}

/// The #7204 after-phase narration: an attempt whose baseline was born
/// ambiguous finishes Incomparable with an empty violations list, even
/// when the edit carries an outside-surface file the incomparable delta
/// never judged. The narration must name the recorded ambiguity and that
/// unjudged path, route to a fresh attempt from a clean state, and must
/// not narrate refused changes that do not exist or claim compliance the
/// cage never evaluated. The control keeps the undo narration for a
/// genuinely violated attempt, where refused changes are real.
#[test]
fn incomparable_empty_violation_narration_names_the_ambiguous_baseline() -> Result<(), String> {
    use crate::app::repair_attempt::{
        BeforeArtifactSource, BeginRepairAttemptOptions, begin_repair_attempt_with,
        edit_cage_policy_from_packet, finish_repair_attempt, write_edit_cage_baseline,
    };
    use crate::edit_cage::{EditCageVerdictStatus, HeadMovement};

    let begin_attempt =
        |root: &Path,
         label: &str|
         -> Result<crate::app::repair_attempt::BeginRepairAttemptResult, String> {
            let workflow = root.join("target/ripr/workflow");
            std::fs::create_dir_all(&workflow)
                .map_err(|error| format!("create {} failed: {error}", workflow.display()))?;
            let before = workflow.join(format!("before-{label}.json"));
            let packet = workflow.join(format!("packet-{label}.json"));
            let baseline = workflow.join(format!("baseline-{label}.json"));
            std::fs::write(&before, b"{}")
                .map_err(|error| format!("write {} failed: {error}", before.display()))?;
            let packet_text = serde_json::json!({
                "seam_id": "seam:sample",
                "allowed_edit_surface": ["tests/target.rs"],
                "forbidden_files": []
            })
            .to_string();
            std::fs::write(&packet, packet_text.as_bytes())
                .map_err(|error| format!("write {} failed: {error}", packet.display()))?;
            let policy = edit_cage_policy_from_packet(&packet_text, "seam:sample")?;
            write_edit_cage_baseline(root, &baseline, &policy)?;
            begin_repair_attempt_with(BeginRepairAttemptOptions {
                root,
                root_argument: root,
                seam_id: "seam:sample",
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
        };
    let make_allowed_edit = |root: &Path| -> Result<(), String> {
        let test_path = root.join("tests/target.rs");
        std::fs::create_dir_all(
            test_path
                .parent()
                .ok_or_else(|| "test path has no parent".to_string())?,
        )
        .map_err(|error| format!("create tests dir failed: {error}"))?;
        std::fs::write(&test_path, "#[test]\nfn focused() {}\n")
            .map_err(|error| format!("write {} failed: {error}", test_path.display()))
    };
    let finish_after_edit = |root: &Path,
                             prepared: &crate::app::repair_attempt::BeginRepairAttemptResult|
     -> Result<crate::app::repair_attempt::RepairAttemptAfter, String> {
        let retained_packet = root.join(
            crate::app::repair_attempt::find_manifest_artifact_by_role(
                &prepared.manifest,
                "agent_packet",
            )
            .ok_or("attempt has no retained agent_packet")?
            .path
            .clone(),
        );
        finish_repair_attempt(
            root,
            &prepared.manifest.repair_attempt_id,
            &retained_packet,
            HeadMovement::AdmitDescendantCommits,
        )
    };

    // The discriminating case: an ambiguous baseline makes the attempt
    // Incomparable with nothing refused, and the edit carries an
    // outside-surface file the incomparable delta never judged.
    let ambiguous_root = unique_command_test_dir("incomparable-ambiguous-narration");
    std::fs::create_dir_all(&ambiguous_root)
        .map_err(|error| format!("create {} failed: {error}", ambiguous_root.display()))?;
    let ambiguous_result = (|| -> Result<(), String> {
        init_sample_repo(&ambiguous_root)?;
        crate::testing::fixture_git::stage_case_collision_index_entries(&ambiguous_root)?;
        let prepared = begin_attempt(&ambiguous_root, "ambiguous")?;
        make_allowed_edit(&ambiguous_root)?;
        std::fs::create_dir_all(ambiguous_root.join("src"))
            .map_err(|error| format!("create src dir failed: {error}"))?;
        std::fs::write(ambiguous_root.join("src/extra.rs"), "fn extra() {}\n")
            .map_err(|error| format!("write outside edit failed: {error}"))?;
        let after = finish_after_edit(&ambiguous_root, &prepared)?;
        if after.verdict.status != EditCageVerdictStatus::Incomparable {
            return Err(format!(
                "an ambiguous-baseline attempt must finish Incomparable, got {:?}",
                after.verdict.status
            ));
        }
        if !after.verdict.violations.is_empty() {
            return Err(format!(
                "the #7204 refusal carries no violations, got {:?}",
                after.verdict.violations
            ));
        }
        let lines = repair_after_cage_recovery_lines(
            &ambiguous_root,
            None,
            "seam:sample",
            &prepared.manifest.repository_head,
            &after,
            None,
        );
        let joined = lines.join("\n");
        if joined.contains("undo the refused changes") {
            return Err(format!(
                "an Incomparable refusal with empty violations must not narrate refused changes that do not exist:\n{joined}"
            ));
        }
        if joined.contains("broke no cage rule") {
            return Err(format!(
                "an incomparable delta skipped policy evaluation, so the narration must not claim compliance:\n{joined}"
            ));
        }
        if !joined.contains("`src/extra.rs`") {
            return Err(format!(
                "the narration must name the changed path the cage never judged:\n{joined}"
            ));
        }
        if !joined.contains("git stash -u") {
            return Err(format!(
                "the narration must warn that a plain git stash leaves untracked files behind:\n{joined}"
            ));
        }
        if !joined.contains("ambiguous") {
            return Err(format!(
                "the narration must name the recorded baseline ambiguity:\n{joined}"
            ));
        }
        if !joined.contains("--phase before") {
            return Err(format!(
                "the narration must keep the fresh-attempt before-phase route:\n{joined}"
            ));
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&ambiguous_root)
        .map_err(|error| format!("remove {} failed: {error}", ambiguous_root.display()))?;
    ambiguous_result?;

    // The control: a violated attempt has real refused changes and keeps
    // the undo narration.
    let violated_root = unique_command_test_dir("violated-keeps-undo-narration");
    std::fs::create_dir_all(&violated_root)
        .map_err(|error| format!("create {} failed: {error}", violated_root.display()))?;
    let violated_result = (|| -> Result<(), String> {
        init_sample_repo(&violated_root)?;
        let prepared = begin_attempt(&violated_root, "violated")?;
        // An edit outside the allowed test surface: real refused changes.
        std::fs::write(violated_root.join("outside.rs"), "fn stray() {}\n")
            .map_err(|error| format!("write outside edit failed: {error}"))?;
        let after = finish_after_edit(&violated_root, &prepared)?;
        if after.verdict.violations.is_empty() {
            return Err("the control edit must produce real violations".to_string());
        }
        let lines = repair_after_cage_recovery_lines(
            &violated_root,
            None,
            "seam:sample",
            &prepared.manifest.repository_head,
            &after,
            None,
        );
        let joined = lines.join("\n");
        if !joined.contains("undo the refused changes") {
            return Err(format!(
                "a violated attempt with real violations keeps the undo narration:\n{joined}"
            ));
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&violated_root)
        .map_err(|error| format!("remove {} failed: {error}", violated_root.display()))?;
    violated_result
}

/// The recording dispatch routes by attempt state as well as refusal
/// family (#5262 review, #7378): the trusted-surface refusal — which only
/// ever fires after the durable finish — records beside the committed
/// after verdict through the terminal authority. Every other family keeps
/// the resumable authority while the attempt is resumable; once a
/// terminal failure (the edit cage, an incomparable finish) has
/// committed the verdict, the resumable authority's guard refusal routes
/// the narration to the terminal authority instead of dropping it, so
/// `agent status` can say why the attempt ended.
#[test]
fn after_phase_refusal_recording_routes_trusted_surface_to_the_terminal_authority()
-> Result<(), String> {
    use crate::app::repair_attempt::{
        RepairAttemptState, TRUSTED_SURFACE_REFUSAL_TAIL, load_repair_attempt_manifest,
    };
    use crate::testing::fixture_git::fixture_git_ok as run_git;

    // The attempt authority requires an exact Git top-level, so the
    // fixture is a real repository, not a plain temp directory.
    let root = unique_command_test_dir("refusal-recording-dispatch");
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {} failed: {error}", root.display()))?;
    run_git(&root, &["init"]).map_err(|error| format!("fixture git init: {error}"))?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )
    .map_err(|error| format!("fixture git email: {error}"))?;
    run_git(&root, &["config", "user.name", "RIPR Test"])
        .map_err(|error| format!("fixture git name: {error}"))?;
    let readme = root.join("README.md");
    std::fs::write(&readme, "# test\n")
        .map_err(|error| format!("write {} failed: {error}", readme.display()))?;
    run_git(&root, &["add", "."]).map_err(|error| format!("fixture git add: {error}"))?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])
        .map_err(|error| format!("fixture git commit: {error}"))?;
    let result = (|| -> Result<(), String> {
        let manifest = prepare_and_finish_sample_attempt(&root, "dispatch")?;
        let attempt_id = &manifest.repair_attempt_id;

        let trusted_error = format!(
            "repair receipt observed repository path {TRUSTED_SURFACE_REFUSAL_TAIL}: src/lib.rs"
        );
        record_after_phase_refusal(
            &root,
            None,
            attempt_id,
            &trusted_error,
            "repair receipt observed repository path outside trusted edit surface: src/lib.rs. To recover: commit the production change, then start a new attempt.",
            false,
            true,
        )?;
        let recorded = load_repair_attempt_manifest(&root, attempt_id)?;
        let refusal = recorded
            .last_after_refusal
            .ok_or("the trusted-surface refusal was not recorded on the finished attempt")?;
        if !refusal.reason.contains("To recover") {
            return Err(format!("recorded refusal lost the recovery: {refusal:?}"));
        }
        if recorded.after.is_none() || recorded.state != RepairAttemptState::ReadyToFinish {
            return Err("the terminal record moved the attempt's finish".to_string());
        }

        // A terminal failure family (the edit cage's refusal is the
        // canonical case) records beside the committed verdict too: the
        // resumable authority's guard refusal routes it to the terminal
        // authority, so the narration reaches `agent status` (#7378). The
        // caller attests its own tail committed the verdict.
        let other_error = "repair attempt changed while the after phase ran; retry the after phase";
        record_after_phase_refusal(&root, None, attempt_id, other_error, "changed", true, false)?;
        let rerouted = load_repair_attempt_manifest(&root, attempt_id)?;
        match rerouted.last_after_refusal {
            Some(refusal) if refusal.reason == "changed" => {}
            other => {
                return Err(format!(
                    "the terminal family must record beside the verdict: {other:?}"
                ));
            }
        }
        if rerouted.after.is_none() || rerouted.state != RepairAttemptState::ReadyToFinish {
            return Err("the terminal record moved the attempt's finish".to_string());
        }

        // A concurrent after phase that LOST the finish commit meets the
        // same resumable guard tail, but its tail never committed the
        // verdict: without its own terminal finish the fallback is
        // refused, so the loser's narration cannot attribute a refusal
        // to the winner's verdict (#7378 review).
        let lost = record_after_phase_refusal(
            &root,
            None,
            attempt_id,
            other_error,
            "losing phase narration",
            false,
            false,
        );
        if lost.is_ok() {
            return Err(
                "a losing phase's refusal must not record beside a verdict it did not commit"
                    .to_string(),
            );
        }
        let guarded = load_repair_attempt_manifest(&root, attempt_id)?;
        match guarded.last_after_refusal {
            Some(refusal) if refusal.reason == "changed" => {}
            other => {
                return Err(format!(
                    "the losing phase's narration replaced the winner's record: {other:?}"
                ));
            }
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"))?;
    result
}

/// #12102 discriminator: the record authority routes on the typed refusal
/// class, not the message text. A reworded narration that no longer
/// carries the historical trusted-surface tail still records through the
/// terminal receipt authority when the class says trusted-surface, and a
/// message that still carries the tail no longer routes there when the
/// class says otherwise — rewording the message cannot move the record.
#[test]
fn after_phase_refusal_recording_reads_the_typed_class_not_the_message() -> Result<(), String> {
    use crate::app::repair_attempt::{TRUSTED_SURFACE_REFUSAL_TAIL, load_repair_attempt_manifest};
    use crate::testing::fixture_git::fixture_git_ok as run_git;

    let root = unique_command_test_dir("refusal-recording-typed-class");
    std::fs::create_dir_all(&root)
        .map_err(|error| format!("create {} failed: {error}", root.display()))?;
    run_git(&root, &["init"]).map_err(|error| format!("fixture git init: {error}"))?;
    run_git(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )
    .map_err(|error| format!("fixture git email: {error}"))?;
    run_git(&root, &["config", "user.name", "RIPR Test"])
        .map_err(|error| format!("fixture git name: {error}"))?;
    let readme = root.join("README.md");
    std::fs::write(&readme, "# test\n")
        .map_err(|error| format!("write {} failed: {error}", readme.display()))?;
    run_git(&root, &["add", "."]).map_err(|error| format!("fixture git add: {error}"))?;
    run_git(&root, &["commit", "--no-gpg-sign", "-m", "initial"])
        .map_err(|error| format!("fixture git commit: {error}"))?;
    let result = (|| -> Result<(), String> {
        let manifest = prepare_and_finish_sample_attempt(&root, "typed-class")?;
        let attempt_id = &manifest.repair_attempt_id;

        // Class trusted-surface with text that does NOT contain the
        // historical tail: the terminal receipt authority accepts the
        // record on the finished attempt, where the resumable authority
        // would refuse — so success proves the class routed it.
        record_after_phase_refusal(
            &root,
            None,
            attempt_id,
            "reworded trusted-surface narration without the historical tail",
            "reworded trusted-surface reason",
            false,
            true,
        )?;
        let recorded = load_repair_attempt_manifest(&root, attempt_id)?;
        match recorded.last_after_refusal {
            Some(refusal) if refusal.reason == "reworded trusted-surface reason" => {}
            other => {
                return Err(format!(
                    "the typed trusted-surface class must route to the terminal receipt authority: {other:?}"
                ));
            }
        }

        // Class other with text that DOES contain the tail: it must not
        // route to the receipt authority. On the finished attempt, without
        // a terminal finish attestation the resumable guard refuses, so an
        // error is the proof the tail text no longer routes.
        let tail_text = format!(
            "repair receipt observed repository path {TRUSTED_SURFACE_REFUSAL_TAIL}: src/lib.rs"
        );
        let misrouted = record_after_phase_refusal(
            &root,
            None,
            attempt_id,
            &tail_text,
            "tail text without the class",
            false,
            false,
        );
        if misrouted.is_ok() {
            return Err(
                "tail text without the trusted-surface class must not reach the terminal receipt authority"
                    .to_string(),
            );
        }
        let guarded = load_repair_attempt_manifest(&root, attempt_id)?;
        match guarded.last_after_refusal {
            Some(refusal) if refusal.reason == "reworded trusted-surface reason" => {}
            other => {
                return Err(format!(
                    "the tail-text call replaced the typed-class record: {other:?}"
                ));
            }
        }
        Ok(())
    })();
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove temp root: {error}"))?;
    result
}

#[test]
fn agent_start_rejects_missing_root_before_analysis() {
    assert_eq!(
        agent(&args(&[
            "start",
            "--root",
            "target/ripr/missing-agent-start-root",
            "--seam-id",
            "f3c9e4d21a0b7c88",
        ])),
        Err(CommandError::Failure(
            "agent start root target/ripr/missing-agent-start-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                .to_string()
        ))
    );
}

#[test]
fn agent_status_rejects_missing_root_before_reading_artifacts() {
    assert_eq!(
        agent(&args(&[
            "status",
            "--root",
            "target/ripr/missing-agent-status-root",
            "--json",
        ])),
        Err(CommandError::Failure(
            "agent status root target/ripr/missing-agent-status-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                .to_string()
        ))
    );
}

#[test]
fn agent_review_summary_rejects_missing_root_before_reading_artifacts() {
    assert_eq!(
        agent(&args(&[
            "review-summary",
            "--root",
            "target/ripr/missing-agent-review-summary-root",
            "--json",
        ])),
        Err(CommandError::Failure(
            "agent review-summary root target/ripr/missing-agent-review-summary-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                .to_string()
        ))
    );
}

#[test]
fn agent_packet_rejects_missing_root_before_analysis() {
    assert_eq!(
        agent(&args(&[
            "packet",
            "--root",
            "target/ripr/missing-agent-packet-root",
            "--seam-id",
            "f3c9e4d21a0b7c88",
            "--json",
        ])),
        Err(CommandError::Failure(
            "agent packet root target/ripr/missing-agent-packet-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                .to_string()
        ))
    );
}

#[test]
fn agent_verify_reports_read_failures() -> Result<(), String> {
    let dir = unique_command_test_dir("agent-verify-read");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;
    let before = dir.join("before.json");
    std::fs::write(&before, outcome_before_json())
        .map_err(|err| format!("write before snapshot: {err}"))?;

    let missing_before = agent(&args(&[
        "verify",
        "--root",
        &dir.display().to_string(),
        "--before",
        &dir.join("missing-before.json").display().to_string(),
        "--after",
        &dir.join("missing-after.json").display().to_string(),
        "--json",
    ]));
    assert!(matches!(
        missing_before,
        Err(CommandError::Failure(message))
            if message.contains("failed to read agent verify --before snapshot")
                && !message.contains("canonicalize")
                && message.contains("repo-exposure-json")
    ));

    let missing_after = agent(&args(&[
        "verify",
        "--root",
        &dir.display().to_string(),
        "--before",
        before.to_string_lossy().as_ref(),
        "--after",
        &dir.join("missing-after.json").display().to_string(),
        "--json",
    ]));
    assert!(matches!(
        missing_after,
        Err(CommandError::Failure(message))
            if message.contains("failed to read agent verify --after snapshot")
                && !message.contains("canonicalize")
                && message.contains("repo-exposure-json")
    ));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn agent_verify_rejects_snapshots_outside_root() -> Result<(), String> {
    let root = unique_command_test_dir("agent-verify-root");
    let outside = unique_command_test_dir("agent-verify-outside");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root dir: {err}"))?;
    std::fs::create_dir_all(&outside).map_err(|err| format!("create outside dir: {err}"))?;
    let before = outside.join("before.json");
    let after = root.join("after.json");
    std::fs::write(&before, outcome_before_json())
        .map_err(|err| format!("write before snapshot: {err}"))?;
    std::fs::write(&after, outcome_after_json())
        .map_err(|err| format!("write after snapshot: {err}"))?;

    let result = agent(&args(&[
        "verify",
        "--root",
        &root.display().to_string(),
        "--before",
        before.to_string_lossy().as_ref(),
        "--after",
        after.to_string_lossy().as_ref(),
        "--json",
    ]));

    assert!(matches!(
        result,
        Err(CommandError::Failure(message)) if message.contains("must stay under root")
    ));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    Ok(())
}

#[test]
fn agent_receipt_reports_read_failures() -> Result<(), String> {
    let dir = unique_command_test_dir("agent-receipt-read");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;

    let missing = agent(&args(&[
        "receipt",
        "--root",
        &dir.display().to_string(),
        "--verify-json",
        &dir.join("missing-agent-verify.json").display().to_string(),
        "--seam-id",
        "seam-a",
        "--json",
    ]));
    assert!(matches!(
        missing,
        Err(CommandError::Failure(message))
            if message.contains("agent receipt --verify-json")
    ));
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn agent_receipt_rejects_verify_json_outside_root() -> Result<(), String> {
    let root = unique_command_test_dir("agent-receipt-root");
    let outside = unique_command_test_dir("agent-receipt-outside");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root dir: {err}"))?;
    std::fs::create_dir_all(&outside).map_err(|err| format!("create outside dir: {err}"))?;
    let verify = outside.join("agent-verify.json");
    std::fs::write(&verify, "{}").map_err(|err| format!("write verify JSON: {err}"))?;

    let result = agent(&args(&[
        "receipt",
        "--root",
        &root.display().to_string(),
        "--verify-json",
        &verify.display().to_string(),
        "--seam-id",
        "seam-a",
        "--json",
    ]));

    assert!(matches!(
        result,
        Err(CommandError::Failure(message)) if message.contains("must stay under root")
    ));
    let _ = std::fs::remove_dir_all(&root);
    let _ = std::fs::remove_dir_all(&outside);
    Ok(())
}

#[test]
fn agent_brief_rejects_missing_root_before_analysis() {
    assert_eq!(
        agent(&args(&[
            "brief",
            "--root",
            "target/ripr/missing-agent-brief-root",
            "--diff",
            "change.diff",
            "--json",
        ])),
        Err(CommandError::Failure(
            "agent brief root target/ripr/missing-agent-brief-root is not a directory; pass the directory that contains the workspace (for a Cargo.toml path, its parent directory)"
                .to_string()
        ))
    );
}

#[test]
fn agent_brief_missing_diff_reads_like_explain_diff() -> Result<(), String> {
    let dir = unique_command_test_dir("agent-brief-missing-diff");
    std::fs::create_dir_all(&dir).map_err(|err| format!("create temp dir: {err}"))?;

    let missing = agent(&args(&[
        "brief",
        "--root",
        &dir.display().to_string(),
        "--diff",
        "missing-change.diff",
        "--json",
    ]));
    assert!(
        matches!(
            missing,
            Err(CommandError::Failure(ref message))
                if message.contains("failed to read agent brief --diff file")
                    && !message.contains("canonicalize")
                    && message.contains("pass the path of an existing unified diff file")
        ),
        "missing brief diff must read like explain --diff, got {missing:?}"
    );
    let _ = std::fs::remove_dir_all(&dir);
    Ok(())
}

#[test]
fn agent_brief_diff_lines_are_normalized_to_requested_root() {
    let diff = "diff --git a/crates/ripr/examples/sample/src/lib.rs b/crates/ripr/examples/sample/src/lib.rs\n--- a/crates/ripr/examples/sample/src/lib.rs\n+++ b/crates/ripr/examples/sample/src/lib.rs\n@@ -8,1 +8,1 @@\n-old\n+new\n";
    let lines = agent_brief_lines_from_diff(Path::new("crates/ripr/examples/sample"), diff);

    assert_eq!(
        lines,
        vec![AgentBriefLine::new(PathBuf::from("src/lib.rs"), 8)]
    );
}

#[test]
fn agent_brief_owner_lines_are_resolved_from_changed_lines() -> Result<(), String> {
    let root = unique_command_test_dir("agent-brief-owner-lines");
    std::fs::create_dir_all(root.join("src")).map_err(|err| format!("create src: {err}"))?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn discounted_total(amount: i32) -> i32 {\n    let discount = 10;\n    amount - discount\n}\n",
    )
    .map_err(|err| format!("write src/lib.rs: {err}"))?;
    let lines = vec![AgentBriefLine::new(PathBuf::from("src/lib.rs"), 3)];

    let owners = agent_brief_owners_for_lines(&root, &lines);

    assert_eq!(owners.len(), 1);
    assert_eq!(owners[0].line, 3);
    assert!(owners[0].owner.ends_with("discounted_total"));
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
    Ok(())
}

#[test]
fn agent_brief_owner_lines_are_best_effort_for_missing_files() -> Result<(), String> {
    let root = unique_command_test_dir("agent-brief-owner-missing");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let lines = vec![AgentBriefLine::new(PathBuf::from("src/missing.rs"), 3)];

    let owners = agent_brief_owners_for_lines(&root, &lines);

    assert!(owners.is_empty());
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
    Ok(())
}

#[test]
fn agent_brief_normalizes_absolute_diff_paths_against_relative_root() -> Result<(), String> {
    let root = unique_repo_relative_test_dir("agent-brief-normalize");
    let src = root.join("src");
    std::fs::create_dir_all(&src).map_err(|err| format!("create src dir: {err}"))?;
    let absolute_file = std::env::current_dir()
        .map_err(|err| format!("read current dir: {err}"))?
        .join(&root)
        .join("src/lib.rs");

    assert_eq!(
        normalize_agent_brief_path(&root, &absolute_file),
        PathBuf::from("src/lib.rs")
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
    Ok(())
}

#[test]
fn agent_brief_files_reject_parent_dir_escape() -> Result<(), String> {
    let root = unique_command_test_dir("agent-brief-files-escape");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;

    let result = resolve_agent_brief_working_set(
        &root,
        &AgentBriefWorkingSet::Files(vec![PathBuf::from("../../secret")]),
    );

    let Err(message) = result else {
        return Err("expected a confinement error, got Ok".to_string());
    };
    assert!(
        message.to_string().contains("must stay under root"),
        "unexpected error: {message}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
    Ok(())
}

#[test]
fn agent_brief_files_reject_absolute_path_outside_root() -> Result<(), String> {
    let root = unique_command_test_dir("agent-brief-files-abs");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    let outside = unique_command_test_dir("agent-brief-files-outside");

    let result = resolve_agent_brief_working_set(
        &root,
        &AgentBriefWorkingSet::Files(vec![outside.join("secret.rs")]),
    );

    let Err(message) = result else {
        return Err("expected a confinement error, got Ok".to_string());
    };
    assert!(
        message.to_string().contains("must stay under root"),
        "unexpected error: {message}"
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
    Ok(())
}

#[test]
fn agent_brief_files_accept_relative_and_absolute_under_root() -> Result<(), String> {
    let root = unique_repo_relative_test_dir("agent-brief-files-ok");
    let src = root.join("src");
    std::fs::create_dir_all(&src).map_err(|err| format!("create src dir: {err}"))?;
    let absolute_under_root = std::env::current_dir()
        .map_err(|err| format!("read current dir: {err}"))?
        .join(&root)
        .join("src/lib.rs");

    let resolved = resolve_agent_brief_working_set(
        &root,
        &AgentBriefWorkingSet::Files(vec![PathBuf::from("src/lib.rs"), absolute_under_root]),
    );

    let Ok(resolved) = resolved else {
        return Err(format!("expected confinement to accept, got {resolved:?}"));
    };
    // Output contract: both spellings resolve to the same confined
    // repo-relative path — not merely any non-empty path (#2100 review).
    assert_eq!(
        resolved.files,
        vec![PathBuf::from("src/lib.rs"), PathBuf::from("src/lib.rs")]
    );
    std::fs::remove_dir_all(&root).map_err(|err| format!("remove temp root: {err}"))?;
    Ok(())
}

#[test]
fn agent_brief_diff_path_must_stay_under_root() -> Result<(), String> {
    let root = unique_command_test_dir("agent-brief-root");
    let outside = unique_command_test_dir("agent-brief-outside");
    std::fs::create_dir_all(&root).map_err(|err| format!("create root: {err}"))?;
    std::fs::create_dir_all(&outside).map_err(|err| format!("create outside: {err}"))?;
    let outside_diff = outside.join("change.diff");
    std::fs::write(&outside_diff, "diff --git a/src/lib.rs b/src/lib.rs\n")
        .map_err(|err| format!("write outside diff: {err}"))?;

    let result =
        resolve_agent_brief_working_set(&root, &AgentBriefWorkingSet::Diff(outside_diff.clone()));
    let err = match result {
        Ok(_) => return Err("outside diff path should be rejected".to_string()),
        Err(err) => err,
    };

    assert!(
        err.to_string().contains("must stay under root"),
        "unexpected error: {err}"
    );

    std::fs::remove_dir_all(&root).map_err(|err| format!("remove root: {err}"))?;
    std::fs::remove_dir_all(&outside).map_err(|err| format!("remove outside: {err}"))?;
    Ok(())
}

#[test]
fn line_ending_only_note_names_skipped_files_and_stays_silent_without_them() -> Result<(), String> {
    let mut after = crate::app::repair_attempt::RepairAttemptAfter {
        attempt_id: crate::app::repair_attempt::RepairAttemptId::parse(
            "repair-attempt-0123456789abcdef01234567",
        )?,
        repository_head: "b".repeat(40),
        delta_sha256: format!("sha256:{}", "0".repeat(64)),
        delta_binding: None,
        receipt_projection_predecessor: None,
        focused_result: None,
        packet_sha256: format!("sha256:{}", "1".repeat(64)),
        line_ending_only_paths: Vec::new(),
        current: true,
        verdict: crate::edit_cage::EditCageVerdict {
            status: crate::edit_cage::EditCageVerdictStatus::Compliant,
            changed_paths: vec!["tests/target.rs".to_string()],
            violations: Vec::new(),
        },
    };
    if let Some(line) = line_ending_only_note(&after) {
        return Err(format!("no skipped file must narrate nothing: {line}"));
    }
    after.line_ending_only_paths = vec!["src/lib.rs".to_string()];
    let line = line_ending_only_note(&after).ok_or("a skipped file must be named")?;
    if !line.contains("`src/lib.rs`")
        || !line.contains("only the line endings changed")
        || line.contains("tests/target.rs")
        || line.contains("more")
    {
        return Err(format!("unexpected note: {line}"));
    }
    // The manifest records the list beside the verdict and round-trips
    // it; an attempt with no skipped file keeps its manifest bytes
    // unchanged (the key is absent).
    let recorded = serde_json::to_value(&after).map_err(|err| err.to_string())?;
    if recorded
        .pointer("/line_ending_only_paths/0")
        .and_then(|v| v.as_str())
        != Some("src/lib.rs")
        || recorded
            .pointer("/verdict/line_ending_only_paths")
            .is_some()
    {
        return Err(format!("unexpected manifest shape: {recorded}"));
    }
    let reread: crate::app::repair_attempt::RepairAttemptAfter =
        serde_json::from_value(recorded).map_err(|err| err.to_string())?;
    if reread != after {
        return Err("the recorded list must round-trip".to_string());
    }
    let mut none = after.clone();
    none.line_ending_only_paths.clear();
    let recorded = serde_json::to_value(&none).map_err(|err| err.to_string())?;
    if recorded.get("line_ending_only_paths").is_some() {
        return Err(format!("an empty list must not be serialized: {recorded}"));
    }
    after.line_ending_only_paths = vec!["src/a\nripr: forged.rs".to_string()];
    let line = line_ending_only_note(&after).ok_or("a skipped file must be named")?;
    if line.contains('\n') || !line.contains("`src/a\\nripr: forged.rs`") {
        return Err(format!("a control character must be escaped: {line:?}"));
    }
    after.line_ending_only_paths = (0..12).map(|index| format!("src/f{index}.rs")).collect();
    let line = line_ending_only_note(&after).ok_or("skipped files must be named")?;
    if !line.contains("`src/f9.rs`")
        || line.contains("`src/f10.rs`")
        || !line.contains("(and 2 more; see the attempt manifest)")
    {
        return Err(format!("the note must stay bounded: {line}"));
    }
    Ok(())
}

#[test]
fn repair_after_cage_recovery_repeats_explicit_store() -> Result<(), String> {
    let after = crate::app::repair_attempt::RepairAttemptAfter {
        attempt_id: crate::app::repair_attempt::RepairAttemptId::parse(
            "repair-attempt-0123456789abcdef01234567",
        )?,
        repository_head: "b".repeat(40),
        delta_sha256: format!("sha256:{}", "0".repeat(64)),
        delta_binding: None,
        receipt_projection_predecessor: None,
        focused_result: None,
        packet_sha256: format!("sha256:{}", "1".repeat(64)),
        line_ending_only_paths: Vec::new(),
        current: false,
        verdict: crate::edit_cage::EditCageVerdict {
            status: crate::edit_cage::EditCageVerdictStatus::Violated,
            changed_paths: Vec::new(),
            violations: Vec::new(),
        },
    };
    let lines = repair_after_cage_recovery_lines(
        Path::new("."),
        Some(Path::new(".ripr/attempts")),
        "seam:sample",
        &"a".repeat(40),
        &after,
        None,
    );
    let joined = lines.join("\n");
    if !joined.contains("--store") || !joined.contains(".ripr/attempts") {
        return Err(format!("cage recovery lost --store: {joined}"));
    }
    if !joined.contains("--phase before") {
        return Err(format!(
            "cage recovery lost the before-phase restart: {joined}"
        ));
    }
    Ok(())
}

/// #8991: when the cage refusal is that the selected file does not parse
/// after the attempt's edit, the narration leads with the plain
/// fix-the-syntax-error statement naming the file, and the existing bounded-recovery
/// detail — the refused-path listing, the region observation, and the
/// CRLF-aware undo route — still follows verbatim below it.
#[test]
fn unparseable_selected_file_refusal_leads_with_the_plain_hint() -> Result<(), String> {
    let after = crate::app::repair_attempt::RepairAttemptAfter {
        attempt_id: crate::app::repair_attempt::RepairAttemptId::parse(
            "repair-attempt-0123456789abcdef01234567",
        )?,
        repository_head: "b".repeat(40),
        delta_sha256: format!("sha256:{}", "0".repeat(64)),
        delta_binding: None,
        receipt_projection_predecessor: None,
        focused_result: None,
        packet_sha256: format!("sha256:{}", "1".repeat(64)),
        line_ending_only_paths: Vec::new(),
        current: true,
        verdict: crate::edit_cage::EditCageVerdict {
            status: crate::edit_cage::EditCageVerdictStatus::Violated,
            changed_paths: vec!["src/lib.rs".to_string()],
            violations: vec![crate::edit_cage::EditCageViolation {
                kind: crate::edit_cage::EditCageViolationKind::OutsideInlineTestRegion,
                path: "src/lib.rs".to_string(),
                reason: "the edit is not a pure insertion of test functions into the selected file's inline test module (`mod tests`: unparseable); production code, the module declaration, and existing tests must stay byte-identical".to_string(),
            }],
        },
    };
    let lines = repair_after_cage_recovery_lines(
        Path::new("."),
        None,
        "seam:sample",
        &"b".repeat(40),
        &after,
        None,
    );
    let first = lines
        .first()
        .ok_or_else(|| "the refusal must narrate at least one line".to_string())?;
    assert_eq!(
        first,
        "`src/lib.rs` does not parse after this attempt's edit — fix the syntax error and start the attempt again.",
        "the refusal must lead with the plain statement: {lines:?}"
    );
    let joined = lines.join("\n");
    for needle in [
        "ripr rejected the attempt: 1 file(s)",
        "`mod tests`: unparseable",
        "attempt `repair-attempt-0123456789abcdef01234567` is terminal",
        "undo the refused changes",
        "`core.autocrlf` can rewrite CRLF",
    ] {
        assert!(
            joined.contains(needle),
            "the recovery detail must follow the hint, missing `{needle}`: {joined}"
        );
    }
    Ok(())
}

/// Negative experiment: an inline-region refusal for any other reason
/// (here a production edit) must not lead with the parse hint; without
/// the region binding the hint would read as a general syntax complaint
/// on a refusal that names no parse failure.
#[test]
fn other_inline_region_refusals_do_not_lead_with_the_parse_hint() -> Result<(), String> {
    let after = crate::app::repair_attempt::RepairAttemptAfter {
        attempt_id: crate::app::repair_attempt::RepairAttemptId::parse(
            "repair-attempt-0123456789abcdef01234567",
        )?,
        repository_head: "b".repeat(40),
        delta_sha256: format!("sha256:{}", "0".repeat(64)),
        delta_binding: None,
        receipt_projection_predecessor: None,
        focused_result: None,
        packet_sha256: format!("sha256:{}", "1".repeat(64)),
        line_ending_only_paths: Vec::new(),
        current: true,
        verdict: crate::edit_cage::EditCageVerdict {
            status: crate::edit_cage::EditCageVerdictStatus::Violated,
            changed_paths: vec!["src/lib.rs".to_string()],
            violations: vec![crate::edit_cage::EditCageViolation {
                kind: crate::edit_cage::EditCageViolationKind::OutsideInlineTestRegion,
                path: "src/lib.rs".to_string(),
                reason: "the edit is not a pure insertion of test functions into the selected file's inline test module (`mod tests`: production_edit); production code, the module declaration, and existing tests must stay byte-identical".to_string(),
            }],
        },
    };
    let lines = repair_after_cage_recovery_lines(
        Path::new("."),
        None,
        "seam:sample",
        &"b".repeat(40),
        &after,
        None,
    );
    let joined = lines.join("\n");
    assert!(
        !joined.contains("does not parse"),
        "a non-parse refusal must not carry the parse hint: {joined}"
    );
    assert!(
        joined.contains("ripr rejected the attempt: 1 file(s)"),
        "the refusal keeps its existing narration: {joined}"
    );
    Ok(())
}
