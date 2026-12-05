//! #6837: ambient diff ordering cannot abort or bypass repair admission.
use super::{
    REPAIR_ROUTE_BOUNDARY_TEST, REPAIR_ROUTE_SEAM, REPAIR_ROUTE_WEAK_TEST, assert_success,
    git_stdout, ignore_remove_dir_all, repair_route_after, repair_route_attempt_id,
    repair_route_before, repair_route_manifest, repair_route_workspace, run_command_with_env,
    run_git, run_ripr,
};
use std::path::PathBuf;

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        ignore_remove_dir_all(&self.0);
    }
}

fn fixture(mode: &str) -> TestResult<Fixture> {
    let fixture = Fixture(repair_route_workspace(&format!("repair orderfile {mode}"))?);
    let orderfile = fixture.0.join(".git/repair orderfile");
    match mode {
        "default" => {}
        "dangling" => {
            assert!(!orderfile.exists(), "the dangling input must be absent");
            run_git(
                &fixture.0,
                &[
                    "config",
                    "diff.orderFile",
                    orderfile.to_str().ok_or("non-UTF-8 orderfile")?,
                ],
            )?;
        }
        "live" => {
            std::fs::write(&orderfile, "tests/pricing.rs\nsrc/lib.rs\n")?;
            run_git(
                &fixture.0,
                &[
                    "config",
                    "diff.orderFile",
                    orderfile.to_str().ok_or("non-UTF-8 orderfile")?,
                ],
            )?;
        }
        _ => return Err(format!("unknown fixture mode {mode}").into()),
    }
    Ok(fixture)
}

#[test]
fn repair_completes_despite_user_orderfile() -> TestResult {
    for mode in ["default", "dangling", "live"] {
        for committed in [false, true] {
            let fixture = fixture(mode)?;
            let root = &fixture.0;
            let attempt = repair_route_attempt_id(&repair_route_before(root)?)?;
            let before = repair_route_manifest(root, &attempt)?;
            assert_eq!(before["state"], "awaiting_edit", "{mode}: {before:#}");
            assert_eq!(before["seam_id"], REPAIR_ROUTE_SEAM);
            std::fs::write(
                root.join("tests/pricing.rs"),
                format!("{REPAIR_ROUTE_WEAK_TEST}{REPAIR_ROUTE_BOUNDARY_TEST}"),
            )?;
            if committed {
                run_git(root, &["add", "tests/pricing.rs"])?;
                // Fixture setup must commit even when ordinary Git would
                // read the hostile orderfile. This per-command override does
                // not change the repository config inherited by ripr.
                run_git(
                    root,
                    &[
                        "-c",
                        "diff.orderFile=/dev/null",
                        "-c",
                        "user.name=RIPR test",
                        "-c",
                        "user.email=ripr@example.invalid",
                        "commit",
                        "--no-gpg-sign",
                        "-qm",
                        "focused boundary test",
                    ],
                )?;
            }
            let after = repair_route_after(root, &attempt);
            assert_success(&after);
            let document: serde_json::Value = serde_json::from_slice(&after.stdout)?;
            assert_eq!(
                document["kind"], "repair_after_result",
                "{mode}: {document:#}"
            );
            let manifest = repair_route_manifest(root, &attempt)?;
            assert_eq!(manifest["state"], "ready_to_finish", "{mode}: {manifest:#}");
            let receipt: serde_json::Value = serde_json::from_slice(&std::fs::read(
                root.join("target/ripr/reports/agent-receipt.json"),
            )?)?;
            // Literal contract oracles: completing the static loop does not run
            // the test or turn advisory evidence into runtime verification.
            assert_eq!(receipt["status"], "advisory", "{mode}: {receipt:#}");
            assert_eq!(receipt["analysis_outcome_status"], "complete");
            assert_eq!(receipt["provenance"]["movement"], "improved");
            assert_eq!(receipt["verification"]["status"], "verification_not_run");
            assert_eq!(receipt["repair_attempt"]["attempt_id"], attempt);
            assert_eq!(
                receipt["repair_attempt"]["edit_cage_verdict"]["status"],
                "compliant"
            );
        }
    }
    Ok(())
}

#[test]
fn dirty_production_requires_recovery_despite_user_orderfile() -> TestResult {
    for mode in ["default", "dangling", "live"] {
        let fixture = fixture(mode)?;
        let root = &fixture.0;
        let production = std::fs::read_to_string(root.join("src/lib.rs"))?;
        std::fs::write(
            root.join("src/lib.rs"),
            format!("{production}\n// dirty production premise\n"),
        )?;
        std::fs::write(
            root.join("tests/pricing.rs"),
            format!("{REPAIR_ROUTE_WEAK_TEST}\n// dirty focused test\n"),
        )?;

        // Independently observe the stimulus with ordinary Git: the live
        // file reverses path order, and the dangling file really aborts it.
        let git = run_command_with_env(
            "git",
            root,
            &[
                "diff",
                "--no-renames",
                "--no-ext-diff",
                "--name-only",
                "-z",
                "HEAD",
                "--",
            ],
            &[("LC_ALL", "C")],
        )?;
        if mode == "dangling" {
            assert_eq!(git.status.code(), Some(128), "{git:?}");
            assert!(String::from_utf8_lossy(&git.stderr).contains("failed to read orderfile"));
        } else {
            assert_success(&git);
            let expected = if mode == "live" {
                b"tests/pricing.rs\0src/lib.rs\0".as_slice()
            } else {
                b"src/lib.rs\0tests/pricing.rs\0".as_slice()
            };
            assert_eq!(
                git.stdout, expected,
                "{mode}: fixture must dirty both tracked files"
            );
        }
        let root_arg = root.to_str().ok_or("non-UTF-8 fixture root")?;
        let refused = run_ripr(&[
            "agent",
            "repair",
            "--json",
            "--root",
            root_arg,
            "--seam-id",
            REPAIR_ROUTE_SEAM,
            "--phase",
            "before",
        ]);
        assert_eq!(refused.status.code(), Some(2), "{mode}: {refused:?}");
        let stderr = String::from_utf8_lossy(&refused.stderr);
        assert!(
            stderr.contains("Uncommitted: src/lib.rs"),
            "{mode}: {stderr}"
        );
        assert!(
            stderr.contains("Commit them (for example `git commit -- src/lib.rs`)"),
            "{mode}: {stderr}"
        );
        assert!(stderr.contains("Nothing was started."), "{mode}: {stderr}");
        assert!(
            !stderr.contains("failed to read orderfile"),
            "{mode}: {stderr}"
        );
        // Admission allocates an operational .before.lock, even on refusal;
        // that store directory is not a published repair attempt.
        let attempts = root.join("target/ripr/repair-attempts");
        if attempts.exists() {
            for entry in std::fs::read_dir(attempts)? {
                assert!(
                    !entry?
                        .file_name()
                        .to_string_lossy()
                        .starts_with("repair-attempt-"),
                    "{mode}: refused premise published an attempt"
                );
            }
        }
        assert!(!root.join("target/ripr/workflow").exists());
    }
    Ok(())
}

/// #16518: an old command or a direct CLI invocation can reach the before
/// phase without reading Check/Pilot/editor's safe guidance first. Both
/// subject routes must preserve the index and working copy when admission
/// refuses. The seam route refuses the dirty premise with safe advice; a stale
/// gap id cannot start on any tree, so since #16958 it is answered as stale
/// before the dirty hold, with no commit advice.
#[test]
fn direct_before_phase_refusals_preserve_staged_work() -> TestResult {
    for state in ["unstaged", "staged", "staged-apart"] {
        let fixture = fixture("default")?;
        let root = &fixture.0;
        let production = std::fs::read_to_string(root.join("src/lib.rs"))?;
        let staged = format!("{production}\n// staged production premise\n");
        std::fs::write(root.join("src/lib.rs"), &staged)?;
        if state != "unstaged" {
            run_git(root, &["add", "src/lib.rs"])?;
        }
        if state == "staged-apart" {
            std::fs::write(
                root.join("src/lib.rs"),
                format!("{staged}\n// different working copy\n"),
            )?;
        }
        let hazardous = state == "staged-apart";
        let index_blob = git_stdout(root, &["rev-parse", ":src/lib.rs"])?;
        let head_blob = git_stdout(root, &["rev-parse", "HEAD:src/lib.rs"])?;
        let worktree_blob = git_stdout(root, &["hash-object", "src/lib.rs"])?;
        assert_ne!(
            worktree_blob, head_blob,
            "{state}: the refusal premise must differ from HEAD in the worktree"
        );
        assert_eq!(
            index_blob != head_blob && index_blob != worktree_blob,
            hazardous,
            "{state}: the negative must have distinct staged work"
        );
        let index_before = git_stdout(root, &["ls-files", "--stage"])?;
        let worktree_before = std::fs::read(root.join("src/lib.rs"))?;
        let root_arg = root.to_str().ok_or("non-UTF-8 fixture root")?;
        for (selector, subject) in [
            ("--seam-id", REPAIR_ROUTE_SEAM),
            (
                "--gap-id",
                "gap:typescript:typescript_preview:direct_refusal_control",
            ),
        ] {
            let mut args = vec![
                "agent", "repair", "--json", "--root", root_arg, selector, subject, "--phase",
                "before",
            ];
            if selector == "--gap-id" {
                args.extend(["--base", "HEAD"]);
            }
            let refused = run_ripr(&args);
            assert_eq!(
                refused.status.code(),
                Some(2),
                "{state} {selector}: {refused:?}"
            );
            let stderr = String::from_utf8_lossy(&refused.stderr);
            if selector == "--gap-id" {
                // #16958: a gap id that names no current gap cannot start on
                // any tree state, so it is answered before the dirty hold and
                // gets no commit-first advice. The preservation checks below
                // still apply.
                assert!(
                    stderr.contains("names no current TypeScript gap")
                        && stderr.contains("No repair attempt was started."),
                    "{state} {selector}: {stderr}"
                );
                assert!(
                    !stderr.contains("Uncommitted:") && !stderr.contains("git commit --"),
                    "{state} {selector}: a stale id must not ask for a commit: {stderr}"
                );
            } else {
                assert!(
                    stderr.contains("Uncommitted: src/lib.rs"),
                    "{state} {selector}: {stderr}"
                );
                assert!(
                    stderr.contains("Nothing was started."),
                    "{state} {selector}: {stderr}"
                );
            }
            let seam = selector == "--seam-id";
            if seam && hazardous {
                assert!(
                    stderr.contains("No commit ripr can print records your files as they are")
                        && stderr.contains("staged changes that differ from its working copy")
                        && stderr.contains("--literal-pathspecs diff --cached -- src/lib.rs"),
                    "{state} {selector}: {stderr}"
                );
                assert!(
                    !stderr.contains("git commit --"),
                    "{state} {selector}: {stderr}"
                );
                assert!(
                    !stderr.contains("then rerun `ripr"),
                    "{state} {selector}: {stderr}"
                );
            } else if seam {
                assert!(
                    stderr.contains("Commit them (for example `git commit -- src/lib.rs`)"),
                    "{state} {selector}: safe dirty work keeps its commit-first recovery: {stderr}"
                );
            }
            assert_eq!(
                git_stdout(root, &["ls-files", "--stage"])?,
                index_before,
                "{state} {selector}: every staged blob and mode must remain unchanged"
            );
            assert_eq!(
                std::fs::read(root.join("src/lib.rs"))?,
                worktree_before,
                "{state} {selector}: the working copy must remain unchanged"
            );
            assert!(!root.join("target/ripr/workflow").exists());
        }
    }
    Ok(())
}

/// An index-only edit to production outside the selected external test file
/// is not a worktree-dirty premise. This valid seam start must remain admitted
/// without suggesting a path commit that would discard the staged copy.
#[test]
fn index_only_production_keeps_admitted_start_and_staged_work() -> TestResult {
    for mode in ["default", "dangling", "live"] {
        let fixture = fixture(mode)?;
        let root = &fixture.0;
        let production = std::fs::read_to_string(root.join("src/lib.rs"))?;
        std::fs::write(
            root.join("src/lib.rs"),
            format!("{production}\n// staged production premise\n"),
        )?;
        run_git(root, &["add", "src/lib.rs"])?;
        std::fs::write(root.join("src/lib.rs"), &production)?;
        let index_blob = git_stdout(root, &["rev-parse", ":src/lib.rs"])?;
        let head_blob = git_stdout(root, &["rev-parse", "HEAD:src/lib.rs"])?;
        let worktree_blob = git_stdout(root, &["hash-object", "src/lib.rs"])?;
        assert_ne!(index_blob, head_blob, "{mode}: staged work must exist");
        assert_eq!(
            worktree_blob, head_blob,
            "{mode}: the working production premise must match HEAD"
        );
        let index_before = git_stdout(root, &["ls-files", "--stage"])?;
        let worktree_before = std::fs::read(root.join("src/lib.rs"))?;
        let root_arg = root.to_str().ok_or("non-UTF-8 fixture root")?;
        let started = run_ripr(&[
            "agent",
            "repair",
            "--json",
            "--root",
            root_arg,
            "--seam-id",
            REPAIR_ROUTE_SEAM,
            "--phase",
            "before",
        ]);
        assert_success(&started);
        let stderr = String::from_utf8_lossy(&started.stderr);
        assert!(stderr.contains("repair started."), "{mode}: {stderr}");
        assert!(!stderr.contains("git commit --"), "{mode}: {stderr}");
        let document: serde_json::Value = serde_json::from_slice(&started.stdout)?;
        let attempt = document["repair_attempt"]["attempt_id"]
            .as_str()
            .ok_or("before result must name its started attempt")?;
        let manifest = repair_route_manifest(root, attempt)?;
        assert_eq!(manifest["state"], "awaiting_edit", "{mode}: {manifest:#}");
        assert_eq!(manifest["seam_id"], REPAIR_ROUTE_SEAM);
        assert_eq!(
            git_stdout(root, &["ls-files", "--stage"])?,
            index_before,
            "{mode}: every staged blob and mode must remain unchanged"
        );
        assert_eq!(
            std::fs::read(root.join("src/lib.rs"))?,
            worktree_before,
            "{mode}: the working copy must remain unchanged"
        );
    }
    Ok(())
}
