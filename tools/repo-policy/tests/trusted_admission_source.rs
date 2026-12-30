//! Queue admission takes code only from a protected ancestor, even if the
//! group is built on an unlanded predecessor. Pull requests pin the preview's
//! first parent, after checking that it belongs to the destination branch.
//!
//! The first parent is the base the merge preview was minted against.
//! GitHub does not re-mint that preview when the base branch moves, so it
//! names a former tip of the base branch for every pull request whose head
//! predates the newest landing. The step therefore proves that the first
//! parent is a commit ON the base branch with one compare read, instead of
//! demanding that it equal the live base tip (#17147).
#![cfg(target_os = "linux")]

use std::fs;
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};

const WORKFLOW: &str = include_str!("../../../.github/workflows/routed-rust.yml");
const MERGE: &str = "cd6f0d2faaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
const BASE: &str = "3b280022bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
const HEAD: &str = "041b9d44cccccccccccccccccccccccccccccccc";
/// A commit of the base branch that is no longer its tip.
const FORMER_BASE: &str = "9f1c0d2e33333333333333333333333333333333";
/// A head the pull request did not request.
const OTHER_HEAD: &str = "5e6f708191919191919191919191919191919191";
static NEXT: AtomicUsize = AtomicUsize::new(0);

fn step_shell(source: &str, name: &str) -> Result<String, String> {
    let marker = format!("      - name: {name}\n");
    let (_, tail) = source.split_once(&marker).ok_or("missing named step")?;
    let step = tail.split("\n      - ").next().ok_or("missing step")?;
    let (_, body) = step.split_once("        run: |\n").ok_or("missing shell")?;
    let shell = body
        .lines()
        .take_while(|line| line.is_empty() || line.starts_with("          "))
        .map(|line| line.strip_prefix("          ").unwrap_or(line))
        .collect::<Vec<_>>()
        .join("\n");
    assert!(!shell.trim().is_empty());
    Ok(shell)
}

fn run(shell: &str, parents: &str, overrides: &[(&str, &str)]) -> Result<(i32, String), String> {
    let temp_root = std::env::temp_dir();
    fs::create_dir_all(&temp_root).map_err(|e| e.to_string())?;
    let scratch = temp_root.join(format!(
        "ripr-trusted-source-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir(&scratch).map_err(|e| e.to_string())?;
    let output = scratch.join("output");
    fs::write(&output, "").map_err(|e| e.to_string())?;
    // On PRs the local merge ref names the base. Queue events need a
    // comparison against the protected branch, including its resolved SHA.
    let script = format!(
        "git() {{ case \"$1\" in fetch) return 0 ;; rev-list) printf '%s\\n' \"$PARENTS\" ;; *) return 90 ;; esac; }}\ngh() {{ if [ \"$EVENT_NAME\" = merge_group ]; then [ \"$4\" = \"repos/$REPOSITORY/compare/refs/heads/main...$GROUP_BASE_SHA?per_page=1\" ] || exit 91; fi; printf '%s\\n' \"$COMPARE_STATUS\"; }}\n{shell}"
    );
    let result = Command::new("timeout")
        .args([
            "--kill-after=1s",
            "5s",
            "bash",
            "--noprofile",
            "--norc",
            "-c",
            &script,
        ])
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .env("EVENT_NAME", "pull_request")
        .env("EVENT_SHA", MERGE)
        .env("GROUP_BASE_SHA", "")
        .env("PARENTS", parents)
        .env("EXPECTED_BASE", BASE)
        .env("EXPECTED_HEAD", HEAD)
        .env("COMPARE_STATUS", "identical")
        .env("GH_TOKEN", "test-token")
        .env("REPOSITORY", "EffortlessMetrics/ripr-swarm")
        .env("GITHUB_WORKSPACE", &scratch)
        .env("GITHUB_OUTPUT", &output)
        .envs(overrides.iter().copied())
        .current_dir(&scratch)
        .output()
        .map_err(|e| e.to_string())?;
    let status = result.status.code().ok_or("shell terminated by signal")?;
    assert_ne!(status, 124, "trusted-source fixture exceeded its deadline");
    let out = fs::read_to_string(&output).map_err(|e| e.to_string())?;
    let _ = fs::remove_dir_all(&scratch);
    Ok((status, out))
}

#[test]
fn pull_request_pins_the_base_of_the_judged_tree() -> Result<(), String> {
    let shell = step_shell(WORKFLOW, "Select trusted admission source")?;
    let (status, output) = run(&shell, &format!("{MERGE} {BASE} {HEAD}"), &[])?;
    assert_eq!(status, 0, "step failed: {output}");
    assert_eq!(
        output,
        format!("sha={BASE}\n"),
        "the trusted bundle must follow the judged tree's base"
    );
    Ok(())
}

#[test]
fn a_one_parent_commit_is_refused() -> Result<(), String> {
    let shell = step_shell(WORKFLOW, "Select trusted admission source")?;
    let (status, output) = run(&shell, &format!("{HEAD} {BASE}"), &[])?;
    assert_ne!(status, 0, "a one-parent commit must refuse: {output}");
    Ok(())
}

/// #17147: a preview minted against a former tip of the base branch is
/// still the merge this pull request names, and must be admitted.
#[test]
fn a_preview_built_on_a_former_base_tip_is_not_refused() -> Result<(), String> {
    let shell = step_shell(WORKFLOW, "Select trusted admission source")?;
    let (status, output) = run(
        &shell,
        &format!("{MERGE} {FORMER_BASE} {HEAD}"),
        &[("COMPARE_STATUS", "ahead")],
    )?;
    assert_eq!(
        status, 0,
        "a preview on a former base tip must be admitted: {output}"
    );
    assert_eq!(
        output,
        format!("sha={FORMER_BASE}\n"),
        "the trusted bundle must follow the judged tree's base"
    );
    Ok(())
}

/// The negative control for the relaxed base comparison: a preview whose
/// first parent is not a commit on the base branch is still refused.
#[test]
fn a_preview_whose_base_is_not_on_the_base_branch_is_refused() -> Result<(), String> {
    let shell = step_shell(WORKFLOW, "Select trusted admission source")?;
    let (status, output) = run(
        &shell,
        &format!("{MERGE} {BASE} {HEAD}"),
        &[("COMPARE_STATUS", "diverged")],
    )?;
    assert_ne!(
        status, 0,
        "a preview based off the base branch must refuse: {output}"
    );
    Ok(())
}

/// The trust bar is unchanged: a preview that does not name the requested
/// head is refused before the base is compared at all.
#[test]
fn a_preview_that_does_not_name_the_requested_head_is_refused() -> Result<(), String> {
    let shell = step_shell(WORKFLOW, "Select trusted admission source")?;
    let (status, output) = run(&shell, &format!("{MERGE} {BASE} {OTHER_HEAD}"), &[])?;
    assert_ne!(
        status, 0,
        "a preview naming another head must refuse: {output}"
    );
    Ok(())
}

/// An unreadable base comparison is not a licence to admit the preview.
#[test]
fn an_unreadable_base_comparison_is_refused() -> Result<(), String> {
    let shell = step_shell(WORKFLOW, "Select trusted admission source")?;
    let (status, output) = run(
        &shell,
        &format!("{MERGE} {BASE} {HEAD}"),
        &[("COMPARE_STATUS", "")],
    )?;
    assert_ne!(
        status, 0,
        "an unreadable base comparison must refuse: {output}"
    );
    Ok(())
}

#[test]
fn a_three_parent_commit_is_refused() -> Result<(), String> {
    let shell = step_shell(WORKFLOW, "Select trusted admission source")?;
    let (status, output) = run(&shell, &format!("{MERGE} {BASE} {HEAD} {HEAD}"), &[])?;
    assert_ne!(status, 0, "a three-parent commit must refuse: {output}");
    Ok(())
}

#[test]
fn queue_control_never_comes_from_an_unlanded_prefix() -> Result<(), String> {
    let shell = step_shell(WORKFLOW, "Select trusted admission source")?;
    for (status, main, anchor, accepted) in [
        ("ahead", FORMER_BASE, FORMER_BASE, Some(FORMER_BASE)),
        ("identical", BASE, BASE, Some(BASE)),
        ("behind", HEAD, BASE, Some(BASE)),
        ("ahead", HEAD, FORMER_BASE, None),
        ("identical", HEAD, HEAD, None),
        ("diverged", HEAD, FORMER_BASE, None),
        ("ahead", "", "", None),
        ("", "", BASE, None),
    ] {
        let response = format!(
            r#"{{"status":"{status}","base_commit":{{"sha":"{main}"}},"merge_base_commit":{{"sha":"{anchor}"}}}}"#
        );
        let (exit, output) = run(
            &shell,
            "",
            &[
                ("EVENT_NAME", "merge_group"),
                ("GROUP_BASE_SHA", BASE),
                ("COMPARE_STATUS", &response),
            ],
        )?;
        assert_eq!(exit == 0, accepted.is_some(), "response: {response}");
        assert_eq!(
            output,
            accepted.map_or_else(String::new, |sha| format!("sha={sha}\n"))
        );
    }
    Ok(())
}
