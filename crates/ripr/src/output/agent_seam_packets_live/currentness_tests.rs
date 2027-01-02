#![cfg(not(ripr_lib_test_skip = "output"))]
use super::*;

#[test]
fn exact_currentness_requires_current_artifact_and_matching_records() {
    assert!(
        classify_validated_source(ArtifactCurrentness::Current, true, Vec::new(), None, None,)
            .is_assignable()
    );
    assert_eq!(
        classify_validated_source(ArtifactCurrentness::Current, false, Vec::new(), None, None,)
            .status,
        STALE
    );
    assert_eq!(
        classify_validated_source(
            ArtifactCurrentness::Historical,
            true,
            Vec::new(),
            None,
            None,
        )
        .status,
        STALE
    );
}

/// Negative control required by issue #3504: the receipt-less legacy
/// freshness shape (`queue_state = queued`, `staleness_status =
/// not_evaluated`) must fail the assignment authority. If the typed stop
/// ever weakened from `status == current` to `status != stale`, this
/// receipt-less `not_evaluated` record would be incorrectly assignable
/// and this assertion would fail.
#[test]
fn receipt_less_not_evaluated_freshness_is_never_assignable() {
    let receipt_less_freshness = GapRecordSourceCurrentness {
        status: NOT_EVALUATED.to_string(),
        queue_state: QUEUED.to_string(),
        reason: "GapRecord queue rendering does not compare the ledger with current git state yet."
            .to_string(),
        refresh_commands: Vec::new(),
        source_kind: None,
        source_path: None,
    };
    assert!(
        !receipt_less_freshness.is_assignable(),
        "not_evaluated is stop-and-refresh, never assignable"
    );
    assert_eq!(
        receipt_less_freshness.status, NOT_EVALUATED,
        "not_evaluated must be preserved exactly, never relabeled as current"
    );
}

#[test]
fn unsupported_source_kind_is_not_evaluated() -> Result<(), String> {
    let root = unique_test_dir("unsupported-source");
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    let ledger = root.join("gap-ledger.json");
    let currentness = evaluate_gap_record_source_currentness(GapRecordSourceInput {
        root: &root,
        gap_ledger_path: &ledger,
        ledger_root: Some(&root.display().to_string()),
        source_kind: Some("records"),
        records_path: Some("records.json"),
        source_identity_error: None,
        records: &[],
    });
    assert_eq!(currentness.status, NOT_EVALUATED);
    assert!(!currentness.is_assignable());
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    Ok(())
}

#[test]
fn wrong_root_is_stale() -> Result<(), String> {
    let root = unique_test_dir("selected-root");
    let other = unique_test_dir("other-root");
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    std::fs::create_dir_all(&other).map_err(|error| format!("create other: {error}"))?;
    let currentness = evaluate_gap_record_source_currentness(GapRecordSourceInput {
        root: &root,
        gap_ledger_path: &root.join("gap-ledger.json"),
        ledger_root: Some(&other.display().to_string()),
        source_kind: Some("repo_exposure"),
        records_path: Some("repo-exposure.json"),
        source_identity_error: None,
        records: &[],
    });
    assert_eq!(currentness.status, STALE);
    assert!(!currentness.is_assignable());
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    std::fs::remove_dir_all(&other).map_err(|error| format!("remove other: {error}"))?;
    Ok(())
}

#[test]
fn refresh_commands_anchor_repo_exposure_to_the_bound_root() -> Result<(), String> {
    let cwd = std::env::current_dir().map_err(|error| format!("current dir: {error}"))?;
    let relative_root = Path::new("selected-root");
    let ledger = Path::new("out/gap-ledger.json");
    let bound = bound_root_path(relative_root);
    assert!(
        bound.is_absolute(),
        "bound root must be absolute: {bound:?}"
    );
    assert_eq!(bound, cwd.join("selected-root"));

    // A declared source that lexically escapes the bound root (`..`) must
    // not survive the containment check: `Path::starts_with` compares
    // un-normalized components, so `<root>/../outside.json` would pass it
    // while naming a file outside the selected repository.
    let default_source = bound.join(DEFAULT_REPO_EXPOSURE_PATH);
    for (declared, expected_source) in [
        (
            Some("reports/repo-exposure.json"),
            bound.join("reports/repo-exposure.json"),
        ),
        (None, default_source.clone()),
        (Some("../outside.json"), default_source.clone()),
        (Some("reports/../../outside.json"), default_source.clone()),
    ] {
        let commands = refresh_commands(relative_root, ledger, Some("repo_exposure"), declared);
        let source_display = crate::output::outcome::display_path(&expected_source);
        let root_display = bound_root(&crate::output::outcome::display_path(relative_root));
        let expected_ledger_command = format!(
            "ripr reports gap-ledger --repo-exposure {} --root {} --out {}",
            shell_arg(&source_display),
            shell_arg(&root_display),
            // #18181: the ledger path is read from the working directory, so
            // the printed `--out` is bound there; `reports gap-ledger` would
            // otherwise anchor a relative `--out` under `--root`.
            shell_arg(&crate::output::outcome::display_path(&bound_root_path(
                Path::new("out/gap-ledger.json")
            )))
        );
        assert_eq!(commands.len(), 2, "{commands:?}");
        assert_eq!(commands[1], expected_ledger_command);
        assert!(
            Path::new(&source_display).is_absolute(),
            "--repo-exposure must be absolute under the bound root: {source_display}"
        );
        assert!(
            commands[0].contains(&shell_arg(&source_display)),
            "check command must name the anchored source: {}",
            commands[0]
        );
        assert!(
            !commands[1].contains("--repo-exposure selected-root/")
                && !commands[1].contains("--repo-exposure target/"),
            "--repo-exposure must not stay relative: {}",
            commands[1]
        );
    }
    Ok(())
}

/// #6960 review: a bound root that keeps a `..` after a symlink must
/// still keep a declared relative source inside it, and an escaping
/// source must still fall back to the default.
#[cfg(unix)]
#[test]
fn declared_source_survives_a_root_that_keeps_a_symlink_parent() -> Result<(), String> {
    // Removed on drop, so a failed setup step does not leak it (#7005).
    let scratch = RemoveOnDrop(unique_test_dir("symlink-parent-declared-source"));
    let base = scratch.0.clone();
    for dir in ["outside/child", "outside/repo", "work/repo"] {
        std::fs::create_dir_all(base.join(dir)).map_err(|err| err.to_string())?;
    }
    std::os::unix::fs::symlink(base.join("outside/child"), base.join("work/link"))
        .map_err(|err| err.to_string())?;
    // A symlink inside the analyzed checkout that points outside it.
    std::os::unix::fs::symlink(base.join("outside/child"), base.join("outside/repo/escape"))
        .map_err(|err| err.to_string())?;
    let root = base.join("work/link/../repo");
    let bound = bound_root_path(&root);
    let inside = Some(bound.join("reports/repo-exposure.json"));
    let absolute = |rel: &str| bound.join(rel).to_string_lossy().into_owned();
    let cases = [
        ("reports/repo-exposure.json".to_string(), inside.clone()),
        (
            "reports/./x/../repo-exposure.json".to_string(),
            inside.clone(),
        ),
        (absolute("reports/repo-exposure.json"), inside.clone()),
        (absolute("reports/x/../repo-exposure.json"), inside.clone()),
        ("../outside.json".to_string(), None),
        ("reports/../../outside.json".to_string(), None),
        (absolute("../outside.json"), None),
        // The root itself is a directory, not a source artifact (#7017).
        ("".to_string(), None),
        (".".to_string(), None),
        ("reports/..".to_string(), None),
        (absolute(""), None),
        // `escape/..` resolves to `outside/`, not the checkout.
        ("escape/../repo-exposure.json".to_string(), None),
        // The root's resolved spelling does not share its prefix: a safe
        // false negative that falls back to the default (#7017).
        (
            base.join("outside/repo/reports/repo-exposure.json")
                .to_string_lossy()
                .into_owned(),
            None,
        ),
    ];
    let results: Vec<_> = cases
        .iter()
        .map(|(declared, _)| contained_source_path(&bound, declared))
        .collect();
    let absolute_commands = refresh_commands(
        &root,
        Path::new("out/gap-ledger.json"),
        Some("repo_exposure"),
        Some(&absolute("reports/repo-exposure.json")),
    );
    let commands = refresh_commands(
        &root,
        Path::new("out/gap-ledger.json"),
        Some("repo_exposure"),
        Some("reports/repo-exposure.json"),
    );

    // Fixture: the root really keeps its `..`.
    assert_eq!(bound, root);
    for ((declared, expected), actual) in cases.iter().zip(results) {
        assert_eq!(&actual, expected, "declared {declared}");
    }
    let expected = crate::output::outcome::display_path(&bound.join("reports/repo-exposure.json"));
    assert!(
        commands[1].contains(&shell_arg(&expected)),
        "declared source must survive: {}",
        commands[1]
    );
    assert!(
        absolute_commands[1].contains(&shell_arg(&expected)),
        "absolute declared source must survive: {}",
        absolute_commands[1]
    );
    Ok(())
}

#[test]
fn check_output_refresh_is_typed_not_replayable() -> Result<(), String> {
    // #5985: a check output records its base but not whether its scope
    // came from `--diff`, so no runnable refresh command can reproduce
    // the recorded run. The route must carry the typed not-replayable
    // state and no runnable command — the previously emitted
    // `ripr check ... > <recorded artifact>` truncated the artifact
    // outside Git and silently rebuilt the ledger at the wrong scope
    // inside Git.
    let root = unique_test_dir("check-output-refresh");
    let reports = root.join("target/ripr/reports");
    std::fs::create_dir_all(&reports).map_err(|error| format!("create reports: {error}"))?;
    let ledger = Path::new("out/gap-ledger.json");
    let check = root.join("target/ripr/reports/check.json");
    let recorded =
        r#"{"base":"origin/trunk","findings":[],"analysis_outcome":{"analysis_complete":true}}"#;
    std::fs::write(&check, recorded).map_err(|error| format!("write check: {error}"))?;
    let recorded_before = std::fs::read_to_string(&check).map_err(|error| {
        format!("the recorded check output must be readable before refresh: {error}")
    })?;

    for source_path in [None, Some("../outside.json")] {
        let currentness = evaluate_gap_record_source_currentness(GapRecordSourceInput {
            root: &root,
            gap_ledger_path: &root.join(ledger),
            ledger_root: Some(&root.display().to_string()),
            source_kind: Some("check_output"),
            records_path: source_path,
            source_identity_error: None,
            records: &[],
        });
        assert_eq!(currentness.status, NOT_EVALUATED);
        assert_eq!(currentness.queue_state, BLOCKED_NOT_EVALUATED);
        assert!(
            !currentness.refresh_replayable(),
            "a check_output route is never replayable: {currentness:?}"
        );
        assert!(
            currentness.refresh_commands.is_empty(),
            "no runnable command may accompany a not-replayable route: {:?}",
            currentness.refresh_commands
        );
        assert!(
            currentness.reason.contains("--diff"),
            "the blocked reason must name the rerun-with-same---diff route: {}",
            currentness.reason
        );
        assert!(
            currentness
                .reason
                .contains("ripr reports gap-ledger --check-output"),
            "the blocked reason must carry the manual ledger route: {}",
            currentness.reason
        );
        let rendered = currentness.json();
        assert_eq!(rendered["refresh_replayable"], serde_json::json!(false));
        assert_eq!(rendered["refresh_commands"], serde_json::json!([]));
    }

    // The recorded artifact is untouched: evaluation never reads or
    // truncates the check output it reports on.
    let recorded_after = std::fs::read_to_string(&check)
        .map_err(|error| format!("the recorded check output must survive: {error}"))?;
    assert_eq!(
        recorded_after, recorded_before,
        "currentness evaluation must not modify the recorded check output"
    );
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    Ok(())
}

#[test]
fn repo_exposure_refresh_stays_replayable_with_commands() -> Result<(), String> {
    // Control: the repo-exposure refresh route keeps its runnable,
    // replayable commands; only the check_output route is withheld.
    let root = unique_test_dir("repo-exposure-refresh-replayable");
    let commands = refresh_commands(
        &root,
        Path::new("out/gap-ledger.json"),
        Some("repo_exposure"),
        None,
    );
    assert_eq!(commands.len(), 2, "{commands:?}");
    let currentness = GapRecordSourceCurrentness::not_evaluated(
        "test reason",
        commands,
        Some("repo_exposure".to_string()),
        None,
    );
    assert!(currentness.refresh_replayable());
    assert_eq!(
        currentness.json()["refresh_replayable"],
        serde_json::json!(true)
    );
    Ok(())
}

#[test]
fn records_ledger_is_not_replayable_but_keeps_its_recovery_route() {
    // PR review on #5985: a records-kind ledger receives the repo-exposure
    // regeneration commands as its recovery path, which replace rather
    // than replay the recorded records input. The typed field must not
    // advertise that as a replay.
    let currentness = GapRecordSourceCurrentness::not_evaluated(
        "gap ledger source kind records has no live snapshot authority",
        vec![
            "ripr check --format repo-exposure-json".to_string(),
            "ripr reports gap-ledger --repo-exposure".to_string(),
        ],
        Some("records".to_string()),
        None,
    );
    assert!(
        !currentness.refresh_replayable(),
        "records input is not reproduced by the regeneration route"
    );
    assert_eq!(
        currentness.json()["refresh_replayable"],
        serde_json::json!(false)
    );
    // An unidentified source kind is likewise not a replay.
    let legacy = GapRecordSourceCurrentness::not_evaluated(
        "legacy ledger has no live snapshot binding",
        vec!["refresh source".to_string()],
        None,
        None,
    );
    assert!(!legacy.refresh_replayable());
}

// Only the Unix symlink-parent test constructs this; without the gate the
// struct is dead code on other platforms.
#[cfg(unix)]
struct RemoveOnDrop(PathBuf);

#[cfg(unix)]
impl Drop for RemoveOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn unique_test_dir(name: &str) -> PathBuf {
    let suffix = crate::testing::unique_temp_suffix();
    std::env::temp_dir().join(format!("ripr-live-currentness-{name}-{suffix}"))
}

/// #23777: a seam-file snapshot holds one production file's seams, so it is
/// never the currentness authority of a ledger, which speaks for the
/// repository. Both fixtures are provenance-valid producer artifacts of the
/// same head with the same seams, so only the scope separates them. Control:
/// the whole-repository snapshot is not refused for its scope.
#[test]
fn seam_file_source_is_not_a_repository_currentness_authority() -> Result<(), String> {
    use crate::testing::fixture_git::fixture_git_ok;
    use crate::testing::verify_fixture::{mint_repo_exposure_snapshot, mint_seam_file_snapshot};
    let root = unique_test_dir("seam-file-source");
    std::fs::create_dir_all(&root).map_err(|error| format!("create root: {error}"))?;
    let root = root
        .canonicalize()
        .map_err(|error| format!("canonicalize root: {error}"))?;
    fixture_git_ok(&root, &["init", "-q"])?;
    fixture_git_ok(&root, &["config", "user.name", "RIPR test"])?;
    fixture_git_ok(
        &root,
        &["config", "user.email", "ripr-test@example.invalid"],
    )?;
    std::fs::write(root.join("Cargo.toml"), "[workspace]\n").map_err(|error| error.to_string())?;
    fixture_git_ok(&root, &["add", "Cargo.toml"])?;
    fixture_git_ok(&root, &["commit", "--no-gpg-sign", "-qm", "fixture"])?;
    let scoped = mint_seam_file_snapshot(&root, "src/pricing.rs", serde_json::json!([]))?;
    let whole = mint_repo_exposure_snapshot(&root, serde_json::json!([]))?;
    std::fs::write(root.join("scoped.json"), scoped).map_err(|error| error.to_string())?;
    std::fs::write(root.join("whole.json"), whole).map_err(|error| error.to_string())?;
    let ledger = root.join("gap-ledger.json");
    let ledger_root = root.display().to_string();
    let evaluate = |source: &str| {
        evaluate_gap_record_source_currentness(GapRecordSourceInput {
            root: &root,
            gap_ledger_path: &ledger,
            ledger_root: Some(&ledger_root),
            source_kind: Some("repo_exposure"),
            records_path: Some(source),
            source_identity_error: None,
            records: &[],
        })
    };
    let scoped = evaluate("scoped.json");
    let whole = evaluate("whole.json");
    std::fs::remove_dir_all(&root).map_err(|error| format!("remove root: {error}"))?;
    assert_eq!(scoped.status, NOT_EVALUATED, "{}", scoped.reason);
    assert!(!scoped.is_assignable());
    assert!(
        scoped
            .reason
            .contains("covers only the seams of `src/pricing.rs`"),
        "the refusal must name the scope: {}",
        scoped.reason
    );
    assert!(
        !whole.reason.contains("covers only the seams"),
        "a whole-repository source is not refused for its scope: {}",
        whole.reason
    );
    Ok(())
}
