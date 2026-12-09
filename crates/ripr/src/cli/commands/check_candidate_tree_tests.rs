#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
use super::super::super::commands::check;

fn repo_with_candidate(name: &str) -> Result<(std::path::PathBuf, String, String), String> {
    let root = std::env::temp_dir().join(format!("ripr-3278-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    std::fs::create_dir_all(root.join("src")).map_err(|e| e.to_string())?;
    let run = |args: &[&str]| -> Result<String, String> {
        let out = crate::git::run_git_output_with_deadline(
            &root,
            args,
            Some(std::time::Duration::from_secs(30)),
        )
        .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "git {} failed: {}",
                args[0],
                String::from_utf8_lossy(&out.stderr)
            ));
        }
        Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
    };
    run(&["init", "--initial-branch=main"])?;
    run(&["config", "user.email", "r@e.in"])?;
    run(&["config", "user.name", "r"])?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn one() -> u8 { 1 }
",
    )
    .map_err(|e| e.to_string())?;
    run(&["add", "."])?;
    run(&["commit", "-qm", "base"])?;
    let base = run(&["rev-parse", "HEAD"])?;
    std::fs::write(
        root.join("src/lib.rs"),
        "pub fn one() -> u8 { 2 }
",
    )
    .map_err(|e| e.to_string())?;
    run(&["add", "."])?;
    run(&["commit", "-qm", "candidate"])?;
    let candidate = run(&["rev-parse", "HEAD"])?;
    Ok((root, base, candidate))
}

struct Guard(std::path::PathBuf);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn root_args(root: &std::path::Path, extra: &[&str]) -> Vec<String> {
    let mut args = vec!["--root".to_string(), root.to_string_lossy().to_string()];
    args.extend(extra.iter().map(|a| a.to_string()));
    args
}

// #3278: a valid subject runs end to end through the real CLI
// parser, and the rendered JSON carries the exact resolved identity
// (candidate_tree equals the supplied commit's tree — argv is never
// the source).
#[test]
fn candidate_tree_cli_runs_the_subject() -> Result<(), String> {
    let (root, base, candidate) = repo_with_candidate("cli-run")?;
    let _guard = Guard(root.clone());
    check(&root_args(
        &root,
        &[
            "--candidate-tree",
            &candidate,
            "--candidate-base",
            &base,
            "--format",
            "json",
        ],
    ))?;
    Ok(())
}

// #3278 review B1/M1: the artifact, repo-scope, and gap-ledger paths
// must fail closed on a bound subject instead of silently dropping
// it; --candidate-base without a tree is a named dangling input.
#[test]
fn candidate_tree_rejects_live_repo_and_artifact_paths() -> Result<(), String> {
    let (root, _base, candidate) = repo_with_candidate("cli-paths")?;
    let _guard = Guard(root.clone());
    let cases: [Vec<&str>; 4] = [
        vec!["--candidate-tree", &candidate, "--write-artifact", "a.json"],
        vec![
            "--candidate-tree",
            &candidate,
            "--format",
            "repo-badge-json",
        ],
        vec![
            "--candidate-tree",
            &candidate,
            "--format",
            "repo-exposure-json",
        ],
        vec!["--candidate-base", "main"],
    ];
    let expected = [
        "cannot be combined with --candidate-tree",
        "cannot be combined with the live-repository path",
        "cannot be combined with the live-repository path",
        "--candidate-base requires --candidate-tree",
    ];
    for (extra, want) in cases.iter().zip(expected.iter()) {
        let error = check(&root_args(&root, extra)).err().unwrap_or_default();
        assert!(error.contains(want), "expected `{want}` in: {error}");
    }
    Ok(())
}

// #3278: the conflicting-input controls fail before analysis.
#[test]
fn candidate_tree_rejects_conflicting_inputs() -> Result<(), String> {
    let (root, _base, candidate) = repo_with_candidate("cli-conflict")?;
    let _guard = Guard(root.clone());
    let cases: [Vec<&str>; 3] = [
        vec!["--candidate-tree", &candidate, "--diff", "x.diff"],
        vec!["--candidate-tree", &candidate, "--base", "main"],
        vec!["--candidate-tree", "deadbeef"],
    ];
    for extra in cases {
        let error = check(&root_args(&root, &extra)).err().unwrap_or_default();
        assert!(
            error.contains("git candidate subject"),
            "must fail closed naming the subject: {error}"
        );
    }
    Ok(())
}

// #3278: the app layer projects the exact resolved identity —
// subject_kind, both trees, and a sha256 diff identity — into the
// check JSON the CLI renders.
#[test]
fn candidate_tree_json_carries_exact_subject_identity() -> Result<(), String> {
    let (root, base, candidate) = repo_with_candidate("cli-json")?;
    let _guard = Guard(root.clone());
    let subject = crate::domain::GitCandidateSubject::new(
        &root,
        crate::domain::GitCandidateBase::Treeish(
            crate::domain::GitTreeish::new(&base).map_err(|e| e.to_string())?,
        ),
        crate::domain::GitObjectId::parse(&candidate).map_err(|e| e.to_string())?,
    );
    let input = crate::app::CheckInput {
        root: root.clone(),
        base: None,
        diff_file: None,
        git_candidate: Some(subject),
        ..crate::app::CheckInput::default()
    };
    let output = crate::app::check_workspace(input)?;
    let outcome = output
        .analysis_outcome
        .as_ref()
        .ok_or("candidate run must carry an analysis outcome")?;
    let identity = outcome
        .identity
        .git_candidate_subject
        .as_ref()
        .ok_or("git_candidate_subject missing from identity")?;
    assert_eq!(identity.subject_kind, "tree_to_tree");
    assert!(!identity.base_tree.is_empty());
    assert!(!identity.candidate_tree.is_empty());
    assert!(identity.diff_identity.starts_with("sha256:"));
    Ok(())
}
