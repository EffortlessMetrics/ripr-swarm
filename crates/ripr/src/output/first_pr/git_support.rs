//! Git inspection and recovery commands for the first-PR facade.

use super::FirstPrOptions;
use crate::agent::loop_commands::shell_arg;
use std::path::Path;
use std::time::Duration;

pub(super) fn missing_base_command(options: &FirstPrOptions) -> String {
    let command = options.command;
    options.base.strip_prefix("origin/")
        .filter(|branch| !branch.trim().is_empty())
        .map(|branch| {
            format!(
                "git fetch origin -- {}; then rerun `ripr {command} --root {} --base {} --head {}`.",
                shell_arg(&base_fetch_refspec(branch)),
                shell_arg(&options.command_root()),
                shell_arg(&options.base),
                shell_arg(&options.head)
            )
        })
        .unwrap_or_else(|| {
            format!(
                "Fetch or choose a local base ref, then rerun `ripr {command} --root {} --base {} --head {}`.",
                shell_arg(&options.command_root()),
                shell_arg(&options.base),
                shell_arg(&options.head)
            )
        })
}

pub(super) fn git_args(args: &[&str]) -> Vec<String> {
    args.iter().map(|arg| (*arg).to_string()).collect()
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct CommandOutput {
    pub(super) code: Option<i32>,
    pub(super) stdout: String,
    stderr: String,
}

impl CommandOutput {
    pub(super) fn success(&self) -> bool {
        matches!(self.code, Some(0))
    }
}

/// Cooperative deadline for the first-pr git probes (#4363): revision,
/// worktree and ref questions that must not pin the command on a hung git.
const FIRST_PR_GIT_DEADLINE: Duration = Duration::from_mins(1);

/// Deadline for the diff-range probes, which walk the whole range and can
/// take far longer than a revision probe on a large pull request.
const FIRST_PR_GIT_DIFF_DEADLINE: Duration = Duration::from_mins(5);

pub(super) fn run_git(root: &Path, args: &[String]) -> Result<CommandOutput, String> {
    let deadline = if args.first().map(String::as_str) == Some("diff") {
        FIRST_PR_GIT_DIFF_DEADLINE
    } else {
        FIRST_PR_GIT_DEADLINE
    };
    run_git_within(root, args, deadline)
}

/// [`run_git`] with the deadline as a parameter, so a test can prove the
/// deadline reaches the shared git runner.
pub(super) fn run_git_within(
    root: &Path,
    args: &[String],
    deadline: Duration,
) -> Result<CommandOutput, String> {
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let output = crate::git::run_git_output_with_deadline(root, &args, Some(deadline))?;
    Ok(CommandOutput {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).trim().to_string(),
    })
}

pub(super) fn command_problem(summary: &str, output: &CommandOutput, fallback: &str) -> String {
    let detail = output
        .stderr
        .trim()
        .lines()
        .next()
        .or_else(|| output.stdout.trim().lines().next())
        .filter(|line| !line.trim().is_empty());
    match detail {
        Some(detail) => format!("{summary} {detail}"),
        None => fallback.to_string(),
    }
}

pub(super) fn git_worktree_available_with_ceiling(
    root: &Path,
    ceiling: Option<&Path>,
) -> Result<bool, String> {
    git_success_with_ceiling(root, &["rev-parse", "--is-inside-work-tree"], ceiling)
}

pub(super) fn git_rev_exists(root: &Path, rev: &str) -> Result<bool, String> {
    let commit = format!("{rev}^{{commit}}");
    git_success(root, &["rev-parse", "--verify", "--quiet", &commit])
}

pub(super) fn git_diff_range_valid(root: &Path, base: &str, head: &str) -> Result<(), String> {
    // Validity probe only (#4006): the exit status is the entire signal —
    // stdout is never parsed, so no path identity flows from this call. It
    // still passes `-z` so the grammar is unambiguous and no C-quoted
    // rendering is ever produced on this route.
    let range = format!("{base}...{head}");
    let output = crate::git::run_git_output_with_deadline(
        root,
        &["diff", "--name-only", "-z", "--no-ext-diff", &range],
        Some(FIRST_PR_GIT_DIFF_DEADLINE),
    )
    .map_err(|err| format!("failed to run git diff: {err}"))?;
    if output.status.success() {
        return Ok(());
    }
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    if stderr.is_empty() {
        Err("git diff failed without stderr".to_string())
    } else {
        Err(stderr)
    }
}

fn git_success(root: &Path, args: &[&str]) -> Result<bool, String> {
    git_success_with_ceiling(root, args, None)
}

fn git_success_with_ceiling(
    root: &Path,
    args: &[&str],
    ceiling: Option<&Path>,
) -> Result<bool, String> {
    let envs: Vec<(&str, &std::ffi::OsStr)> = ceiling
        .map(|c| ("GIT_CEILING_DIRECTORIES", c.as_os_str()))
        .into_iter()
        .collect();
    let output = crate::git::run_git_output_with_deadline_and_env(
        root,
        args,
        &envs,
        Some(FIRST_PR_GIT_DEADLINE),
    )
    .map_err(|err| format!("failed to run git: {err}"))?;
    Ok(output.status.success())
}

/// Fetch refspec with an explicit destination. In a single-branch or shallow
/// checkout the remote has no mapping for the branch, so a bare
/// `git fetch origin -- <branch>` only fills FETCH_HEAD and `origin/<branch>`
/// stays unresolved. Every printed missing-base fetch uses this one spelling.
pub(crate) fn base_fetch_refspec(branch: &str) -> String {
    format!("+refs/heads/{branch}:refs/remotes/origin/{branch}")
}

pub(super) fn fetch_base_command(options: &FirstPrOptions) -> String {
    if let Some(branch) = options.base.strip_prefix("origin/") {
        if branch.is_empty() {
            // Fail closed (#7368): an `origin/` base with an empty branch is
            // an invalid ref that no fetch spelling can make resolve, so
            // fetch-everything advice would be dead recovery. Point at a
            // rerun with a valid base instead; the example ref is concrete so
            // the line stays safe to copy into a shell (an unquoted `<ref>`
            // would parse as redirection).
            return format!(
                "ripr {} --root {} --base origin/main --head HEAD",
                options.command,
                shell_arg(&options.command_root())
            );
        }
        format!(
            "git -C {} fetch origin -- {}",
            shell_arg(&options.command_root()),
            shell_arg(&base_fetch_refspec(branch))
        )
    } else {
        format!(
            "git -C {} fetch --all --prune",
            shell_arg(&options.command_root())
        )
    }
}

pub(super) fn verify_ref_command(options: &FirstPrOptions, rev: &str) -> String {
    format!(
        "git -C {} rev-parse --verify {}",
        shell_arg(&options.command_root()),
        shell_arg(&format!("{rev}^{{commit}}"))
    )
}

/// Human-facing suggested command (#4006 named non-claim): this string is
/// rendered into a blocked-selection message for the operator to read and
/// run — it is never executed by ripr and its output is never machine-parsed,
/// so no path identity flows through it. It intentionally stays
/// human-readable (no `-z`): NUL-delimited output is a machine grammar, and
/// suggesting it to a human reader would degrade the message it lives in.
pub(super) fn diff_range_command(options: &FirstPrOptions) -> String {
    format!(
        "git -C {} diff --name-only --no-ext-diff {}",
        shell_arg(&options.command_root()),
        shell_arg(&format!("{}...{}", options.base, options.head))
    )
}

/// Fetch the base branch with its full history into a shallow clone. Unlike a
/// bare `fetch --unshallow`, the explicit refspec creates `origin/<base>` even
/// in a single-branch clone. Without a nameable `origin/<branch>` base there
/// is nothing to fetch by name, so it falls back to the plain unshallow.
pub(super) fn fetch_base_deep_command(options: &FirstPrOptions) -> String {
    match options.base.strip_prefix("origin/") {
        Some(branch) if !branch.is_empty() => format!(
            "git -C {} fetch --unshallow origin -- {}",
            shell_arg(&options.command_root()),
            shell_arg(&base_fetch_refspec(branch))
        ),
        _ => unshallow_command(options),
    }
}

pub(super) fn unshallow_command(options: &FirstPrOptions) -> String {
    format!(
        "git -C {} fetch --unshallow",
        shell_arg(&options.command_root())
    )
}

pub(super) fn doctor_command(root: &str) -> String {
    format!("ripr doctor --root {}", shell_arg(root))
}
