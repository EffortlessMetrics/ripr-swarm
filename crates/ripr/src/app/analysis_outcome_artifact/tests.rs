#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "app"))]
use super::*;
use crate::agent::loop_commands::WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT;
use crate::analysis_outcome::{
    AnalysisIdentity, AnalysisLimitation, AnalysisLimitationKind, AnalysisOutcomeCounts,
    AnalysisOutcomeKind, AnalysisRecovery, AnalysisRecoveryKind, AnalysisStage,
};

fn workspace_root() -> Result<std::path::PathBuf, String> {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .ok_or_else(|| "expected workspace root above crate manifest".to_string())
}

fn complete_outcome(kind: AnalysisOutcomeKind) -> Result<AnalysisOutcome, String> {
    let mut outcome = AnalysisOutcome::new(
        kind,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 1,
            finding_count: if kind == AnalysisOutcomeKind::CompleteWithFindings {
                1
            } else {
                0
            },
        },
        Vec::new(),
    )?;
    let diff = crate::analysis::load_diff(&workspace_root()?, Some("HEAD"), None, None)?;
    let digest = Sha256::digest(diff.as_bytes());
    outcome.identity.base_revision = Some("HEAD".to_string());
    outcome.identity.input_identity = Some(format!("sha256:{}", digest_hex(digest.as_ref())));
    Ok(outcome)
}

fn incomplete_outcome(kind: AnalysisOutcomeKind) -> Result<AnalysisOutcome, String> {
    AnalysisOutcome::new(
        kind,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts {
            changed_file_count: 1,
            changed_line_count: 1,
            candidate_line_count: 1,
            probe_count: 0,
            finding_count: 0,
        },
        vec![AnalysisLimitation::new(
            AnalysisLimitationKind::ProducerFailure,
            AnalysisStage::AnalysisPipeline,
            AnalysisRecovery::new(AnalysisRecoveryKind::InspectFailure, "inspect the failure")?,
        )],
    )
}

fn artifact(outcome: &AnalysisOutcome, declared_complete: bool) -> Result<Value, String> {
    let root = workspace_root()?;
    Ok(serde_json::json!({
        "schema_version": "0.2",
        "tool": "ripr",
        "root": crate::output::path::display_path(&root),
        "base": outcome.identity.base_revision.as_deref(),
        "analysis_outcome": {
            "analysis_complete": declared_complete,
            "outcome": outcome
        }
    }))
}

#[test]
fn validates_complete_findings_and_zero_outcomes_without_count_inference() -> Result<(), String> {
    for outcome in [
        complete_outcome(AnalysisOutcomeKind::CompleteWithFindings)?,
        complete_outcome(AnalysisOutcomeKind::CompleteNoFindings)?,
    ] {
        let root = workspace_root()?;
        let declared_complete = outcome.kind.is_complete();
        assert_eq!(
            validate_analysis_outcome_artifact(
                &root,
                &root.display().to_string(),
                &artifact(&outcome, declared_complete)?
            ),
            Ok(outcome)
        );
    }
    Ok(())
}

#[test]
fn rejects_findings_bounded_check_document_but_admits_unbounded_control() -> Result<(), String> {
    let outcome = complete_outcome(AnalysisOutcomeKind::CompleteWithFindings)?;
    let root = workspace_root()?;
    let root_display = root.display().to_string();
    let control = artifact(&outcome, true)?;
    assert_eq!(
        validate_analysis_outcome_artifact(&root, &root_display, &control),
        Ok(outcome.clone())
    );
    let mut shapes = Vec::new();
    for member in [
        serde_json::json!(false),
        serde_json::json!("false"),
        serde_json::Value::Null,
    ] {
        let mut bounded = artifact(&outcome, true)?;
        bounded["analysis_outcome"]["document_complete"] = member;
        shapes.push(bounded);
    }
    // Legacy shape: no document_complete member, run_limitations only.
    let mut legacy = artifact(&outcome, true)?;
    legacy["run_limitations"] = serde_json::json!([
        {"category": "limited_findings_bound", "run_status": "limited_findings_bound"}
    ]);
    shapes.push(legacy);
    for bounded in shapes {
        let result = validate_analysis_outcome_artifact(&root, &root_display, &bounded);
        assert!(
            matches!(&result, Err(AnalysisOutcomeArtifactError::Invalid(reason))
                if reason.contains("findings-bounded")),
            "{bounded}: {result:?}"
        );
    }
    Ok(())
}

#[test]
fn preserves_incomplete_and_unsupported_kinds() -> Result<(), String> {
    for kind in [
        AnalysisOutcomeKind::PartialWithLimitations,
        AnalysisOutcomeKind::UnsupportedInput,
    ] {
        let outcome = incomplete_outcome(kind)?;
        let root = workspace_root()?;
        assert_eq!(
            validate_analysis_outcome_artifact(
                &root,
                &root.display().to_string(),
                &artifact(&outcome, false)?
            ),
            Ok(outcome)
        );
    }
    Ok(())
}

#[test]
fn rejects_missing_envelope_and_declared_completeness_disagreement() -> Result<(), String> {
    let outcome = complete_outcome(AnalysisOutcomeKind::CompleteNoFindings)?;
    let root = workspace_root()?;
    let root_display = root.display().to_string();
    let mut missing = artifact(&outcome, true)?;
    missing
        .as_object_mut()
        .ok_or_else(|| "fixture should be an object".to_string())?
        .remove("analysis_outcome");
    assert_eq!(
        validate_analysis_outcome_artifact(&root, &root_display, &missing),
        Err(AnalysisOutcomeArtifactError::Invalid(
            "Analysis outcome artifact is missing the analysis_outcome envelope.".to_string()
        ))
    );
    assert_eq!(
        validate_analysis_outcome_artifact(&root, &root_display, &artifact(&outcome, false)?,),
        Err(AnalysisOutcomeArtifactError::Invalid(
            "Analysis outcome artifact completeness disagrees with its typed outcome.".to_string()
        ))
    );
    // Use an absolute path that cannot accidentally resolve back into the
    // checkout. Hosted CI places `CARGO_TARGET_DIR` outside the checkout,
    // while local Cargo commonly creates an in-tree `target`; using the
    // relative `target` path would therefore exercise different Git
    // discovery behavior in the two environments.
    let invalid_root = std::env::temp_dir().join(format!(
        "ripr-analysis-outcome-invalid-root-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&invalid_root);
    assert!(matches!(
        validate_analysis_outcome_artifact(
            &invalid_root,
            &root_display,
            &artifact(&outcome, true)?,
        ),
        Err(AnalysisOutcomeArtifactError::Invalid(reason))
            if reason.contains("Current analysis input could not be established")
    ));
    Ok(())
}

#[test]
fn rejects_invalid_producer_metadata_and_identity() -> Result<(), String> {
    let outcome = complete_outcome(AnalysisOutcomeKind::CompleteNoFindings)?;
    let root = workspace_root()?;
    let root_display = root.display().to_string();

    let mut unknown_tool = artifact(&outcome, true)?;
    unknown_tool["tool"] = Value::String("other".to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(&root, &root_display, &unknown_tool),
        Err(AnalysisOutcomeArtifactError::Invalid(
            "Analysis outcome artifact has an unknown producer tool.".to_string()
        ))
    );

    let mut wrong_schema = artifact(&outcome, true)?;
    wrong_schema["schema_version"] = Value::String("0.1".to_string());
    assert!(matches!(
        validate_analysis_outcome_artifact(&root, &root_display, &wrong_schema),
        Err(AnalysisOutcomeArtifactError::Invalid(reason))
            if reason.contains("unsupported schema_version")
    ));

    let mut wrong_root = artifact(&outcome, true)?;
    wrong_root["root"] = Value::String("other-root".to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(&root, &root_display, &wrong_root),
        Err(AnalysisOutcomeArtifactError::Invalid(
            "Analysis outcome artifact root does not match the review root.".to_string()
        ))
    );

    let mut missing_complete = artifact(&outcome, true)?;
    missing_complete["analysis_outcome"]
        .as_object_mut()
        .ok_or_else(|| "expected outcome envelope".to_string())?
        .remove("analysis_complete");
    assert!(matches!(
        validate_analysis_outcome_artifact(&root, &root_display, &missing_complete),
        Err(AnalysisOutcomeArtifactError::Invalid(reason))
            if reason.contains("missing boolean analysis_complete")
    ));

    let mut missing_outcome = artifact(&outcome, true)?;
    missing_outcome["analysis_outcome"]
        .as_object_mut()
        .ok_or_else(|| "expected outcome envelope".to_string())?
        .remove("outcome");
    assert!(matches!(
        validate_analysis_outcome_artifact(&root, &root_display, &missing_outcome),
        Err(AnalysisOutcomeArtifactError::Invalid(reason))
            if reason.contains("missing the typed outcome")
    ));

    let mut invalid_typed = artifact(&outcome, true)?;
    invalid_typed["analysis_outcome"]["outcome"]["kind"] = Value::String("not-a-kind".to_string());
    assert!(matches!(
        validate_analysis_outcome_artifact(&root, &root_display, &invalid_typed),
        Err(AnalysisOutcomeArtifactError::Invalid(reason))
            if reason.contains("invalid typed outcome")
    ));

    let mut wrong_base = artifact(&outcome, true)?;
    wrong_base["base"] = Value::String("origin/main".to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(&root, &root_display, &wrong_base),
        Err(AnalysisOutcomeArtifactError::Invalid(
            "Analysis outcome artifact base does not match its typed identity.".to_string()
        ))
    );

    let mut option_like_base = artifact(&outcome, true)?;
    option_like_base["base"] = Value::String("--output".to_string());
    option_like_base["analysis_outcome"]["outcome"]["identity"]["base_revision"] =
        Value::String("--output".to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(&root, &root_display, &option_like_base),
        Err(AnalysisOutcomeArtifactError::Invalid(
            "Analysis outcome artifact base must not begin with '-'.".to_string()
        ))
    );

    let mut wrong_identity = artifact(&outcome, true)?;
    wrong_identity["analysis_outcome"]["outcome"]["identity"]["input_identity"] =
        Value::String("sha256:wrong".to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(&root, &root_display, &wrong_identity),
        Err(AnalysisOutcomeArtifactError::Invalid(
            "Analysis outcome artifact input identity does not match the current diff.".to_string()
        ))
    );
    Ok(())
}

/// RIPR-SPEC-0116 amendment: an artifact whose `head.source` is
/// `working_tree` is checked against the working-tree diff, and any other
/// artifact against the committed diff. The fixture's two diffs differ
/// (an uncommitted edit on a clean `HEAD`), so each identity is accepted
/// only under its own head source.
#[test]
fn validates_working_tree_head_source_against_the_working_tree_diff() -> Result<(), String> {
    use crate::testing::fixture_git::{fixture_git_ok, remove_fixture_tree};
    let root = std::env::temp_dir().join(format!(
        "ripr-analysis-outcome-working-tree-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    std::fs::create_dir_all(root.join("src"))
        .map_err(|error| format!("create fixture: {error}"))?;
    fixture_git_ok(&root, &["init", "-q", "-b", "main"])?;
    fixture_git_ok(&root, &["config", "user.email", "test@test.com"])?;
    fixture_git_ok(&root, &["config", "user.name", "Test"])?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() -> i32 { 1 }\n")
        .map_err(|error| format!("write lib.rs: {error}"))?;
    fixture_git_ok(&root, &["add", "."])?;
    fixture_git_ok(&root, &["commit", "-q", "-m", "base"])?;
    std::fs::write(root.join("src/lib.rs"), "pub fn f() -> i32 { 2 }\n")
        .map_err(|error| format!("write dirty lib.rs: {error}"))?;
    let identity_of = |diff: String| {
        let digest = Sha256::digest(diff.as_bytes());
        format!("sha256:{}", digest_hex(digest.as_ref()))
    };
    let working_tree_identity = identity_of(crate::analysis::load_worktree_diff(
        &root,
        Some("HEAD"),
        None,
    )?);
    let committed_identity =
        identity_of(crate::analysis::load_diff(&root, Some("HEAD"), None, None)?);
    assert_ne!(
        working_tree_identity, committed_identity,
        "fixture precondition: the working-tree and committed diffs must differ"
    );
    let root_display = root.display().to_string();
    let artifact_for = |identity: &str, head_source: Option<&str>| -> Result<Value, String> {
        let mut outcome = complete_outcome(AnalysisOutcomeKind::CompleteNoFindings)?;
        outcome.identity.input_identity = Some(identity.to_string());
        let mut value = artifact(&outcome, true)?;
        value["root"] = Value::String(root_display.clone());
        if let Some(source) = head_source {
            value["head"] = serde_json::json!({ "source": source });
        }
        Ok(value)
    };
    let mismatch = Err(AnalysisOutcomeArtifactError::Invalid(
        "Analysis outcome artifact input identity does not match the current diff.".to_string(),
    ));
    let accepted = validate_analysis_outcome_artifact(
        &root,
        &root_display,
        &artifact_for(&working_tree_identity, Some("working_tree"))?,
    );
    let committed_accepted = validate_analysis_outcome_artifact(
        &root,
        &root_display,
        &artifact_for(&committed_identity, Some("commit"))?,
    );
    let working_tree_identity_as_commit = validate_analysis_outcome_artifact(
        &root,
        &root_display,
        &artifact_for(&working_tree_identity, Some("commit"))?,
    );
    let committed_identity_as_working_tree = validate_analysis_outcome_artifact(
        &root,
        &root_display,
        &artifact_for(&committed_identity, Some("working_tree"))?,
    );
    let working_tree_identity_without_head = validate_analysis_outcome_artifact(
        &root,
        &root_display,
        &artifact_for(&working_tree_identity, None)?,
    );
    remove_fixture_tree(&root)?;
    assert!(accepted.is_ok(), "{accepted:?}");
    assert!(committed_accepted.is_ok(), "{committed_accepted:?}");
    assert_eq!(working_tree_identity_as_commit, mismatch);
    assert_eq!(committed_identity_as_working_tree, mismatch);
    assert_eq!(working_tree_identity_without_head, mismatch);
    Ok(())
}

#[test]
fn decodes_the_encoded_root_once_and_keeps_percent_named_workspaces_apart() -> Result<(), String> {
    // #15239: `ripr check --format json` writes `root` through the stable
    // path encoder, which spells a literal `%` as `%25`. Two distinct
    // workspaces, `r_100%x` and a literal `r_100%25x`, therefore record
    // `r_100%25x` and `r_100%2525x`. Each must accept its own artifact
    // and refuse the other's: matching the raw recorded text as a path
    // would let the literal `r_100%25x` workspace accept the `r_100%x`
    // artifact.
    let base = std::env::temp_dir().join(format!(
        "ripr-analysis-outcome-percent-root-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&base);
    let encoded_looking = base.join("r_100%x");
    let literal = base.join("r_100%25x");
    for dir in [&encoded_looking, &literal] {
        std::fs::create_dir_all(dir).map_err(|error| format!("create {dir:?}: {error}"))?;
    }
    let outcome = AnalysisOutcome::new(
        AnalysisOutcomeKind::NoScope,
        AnalysisIdentity::default(),
        AnalysisOutcomeCounts::default(),
        Vec::new(),
    )?;
    let written_for = |root: &Path| -> Value {
        serde_json::json!({
            "schema_version": "0.2",
            "tool": "ripr",
            "root": crate::output::path::display_path(root),
            "base": null,
            "analysis_outcome": {
                "analysis_complete": true,
                "outcome": outcome
            }
        })
    };
    let encoded_artifact = written_for(&encoded_looking);
    let literal_artifact = written_for(&literal);
    let fixture = (
        encoded_artifact["root"].as_str().map(str::to_string),
        literal_artifact["root"].as_str().map(str::to_string),
    );
    // The review side passes its own unencoded spelling, as the CLI
    // callers build it with `output::outcome::display_path`.
    let check = |root: &Path, value: &Value| {
        validate_analysis_outcome_artifact(root, &crate::output::outcome::display_path(root), value)
    };
    let own_encoded = check(&encoded_looking, &encoded_artifact);
    let own_literal = check(&literal, &literal_artifact);
    let literal_reads_encoded = check(&literal, &encoded_artifact);
    let encoded_reads_literal = check(&encoded_looking, &literal_artifact);
    let _ = std::fs::remove_dir_all(&base);

    assert_eq!(
        fixture,
        (
            Some(format!(
                "{}/r_100%25x",
                crate::output::path::display_path(&base)
            )),
            Some(format!(
                "{}/r_100%2525x",
                crate::output::path::display_path(&base)
            )),
        ),
        "fixture precondition: the producer encodes each literal `%`"
    );
    assert_eq!(own_encoded, Ok(outcome.clone()));
    assert_eq!(own_literal, Ok(outcome));
    let mismatch = Err(AnalysisOutcomeArtifactError::Invalid(
        "Analysis outcome artifact root does not match the review root.".to_string(),
    ));
    assert_eq!(literal_reads_encoded, mismatch);
    assert_eq!(encoded_reads_literal, mismatch);
    Ok(())
}

#[test]
fn accepts_differently_spelled_same_root_and_refuses_another_directory() -> Result<(), String> {
    // #15239: the artifact records an absolute root while the reviewer
    // passes a relative one (`--root .` in the CLI). Lib tests run with
    // the crate manifest directory as the working directory, so `../..`
    // is a relative spelling of the workspace root.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let cwd = std::env::current_dir().map_err(|error| format!("current dir: {error}"))?;
    assert_eq!(
        std::fs::canonicalize(&cwd).map_err(|error| format!("canonicalize cwd: {error}"))?,
        std::fs::canonicalize(manifest)
            .map_err(|error| format!("canonicalize manifest: {error}"))?,
        "test precondition: lib tests run from the crate manifest directory"
    );
    let outcome = complete_outcome(AnalysisOutcomeKind::CompleteNoFindings)?;
    let absolute = workspace_root()?;
    let absolute_display = crate::output::path::display_path(&absolute);
    let relative = Path::new("../..");
    let absolute_recorded = artifact(&outcome, true)?;
    assert_eq!(
        absolute_recorded["root"],
        Value::String(absolute_display.clone()),
        "fixture records the absolute root"
    );

    // Absolute recording, relative review root.
    assert_eq!(
        validate_analysis_outcome_artifact(relative, "../..", &absolute_recorded),
        Ok(outcome.clone())
    );
    // Relative recording, absolute review root.
    let mut relative_recorded = absolute_recorded.clone();
    relative_recorded["root"] = Value::String("../..".to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(&absolute, &absolute_display, &relative_recorded),
        Ok(outcome.clone())
    );
    // A non-normalized absolute spelling of the same directory.
    let mut dotted_recorded = absolute_recorded.clone();
    dotted_recorded["root"] =
        Value::String(absolute.join("crates").join("..").display().to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(&absolute, &absolute_display, &dotted_recorded),
        Ok(outcome.clone())
    );

    // Another existing directory still fails closed, in either spelling.
    let mismatch = Err(AnalysisOutcomeArtifactError::Invalid(
        "Analysis outcome artifact root does not match the review root.".to_string(),
    ));
    let mut other_absolute = absolute_recorded.clone();
    other_absolute["root"] = Value::String(manifest.display().to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(relative, "../..", &other_absolute),
        mismatch
    );
    let mut other_relative = absolute_recorded.clone();
    other_relative["root"] = Value::String(".".to_string());
    assert_eq!(
        validate_analysis_outcome_artifact(&absolute, &absolute_display, &other_relative),
        mismatch
    );
    // A missing root member fails closed.
    let mut no_root = absolute_recorded;
    if let Some(object) = no_root.as_object_mut() {
        object.remove("root");
    }
    assert_eq!(
        validate_analysis_outcome_artifact(&absolute, &absolute_display, &no_root),
        mismatch
    );
    Ok(())
}

#[test]
fn classifies_non_not_found_artifact_io_as_invalid() -> Result<(), String> {
    let root = std::env::temp_dir().join(format!(
        "ripr-analysis-outcome-io-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|error| format!("clock before epoch: {error}"))?
            .as_nanos()
    ));
    let artifact_path = root.join(WORKFLOW_ANALYSIS_OUTCOME_ARTIFACT);
    std::fs::create_dir_all(&artifact_path)
        .map_err(|error| format!("create directory artifact: {error}"))?;
    let result =
        read_analysis_outcome_artifact_at(&root, &root.display().to_string(), &artifact_path);
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove test root: {error}"))?;
    assert!(matches!(
        result,
        Err(AnalysisOutcomeArtifactError::Invalid(reason))
            if reason.contains("is unavailable")
    ));
    Ok(())
}

#[test]
fn derives_analysis_outcome_path_from_custom_verify_directory() -> Result<(), String> {
    assert_eq!(
        analysis_outcome_artifact_path_for_verify(Path::new("target/custom/agent-verify.json"))?,
        Path::new("target/custom/analysis-outcome.json")
    );
    Ok(())
}
