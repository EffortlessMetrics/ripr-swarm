//! #17756: a bare `ripr check` in a GitHub Actions pull-request job keeps its
//! repository default base, but names the branch the pull request merges
//! into when that is not the base it compared against.
//!
//! The default base (`origin/HEAD`, then `origin/main`, ...) is the right
//! comparison for a pull request into the default branch. A pull request into
//! `develop` or `release/x` merges into another branch, so the default diff
//! also holds that branch's own commits. The default stays unchanged, because
//! an environment-driven base would make the same command analyze a different
//! range on a developer machine and in CI. Instead `check` says which branch
//! the pull request targets and the `--base` that compares against it, and a
//! refusal for an unresolved default base names the fetch that brings it in.

/// The branch a GitHub Actions `pull_request` job merges into: the
/// `GITHUB_BASE_REF` value when `GITHUB_ACTIONS` is `true`. `None` outside a
/// pull-request job (the variable is empty for push and merge-queue events)
/// and for a value outside the plain branch-name characters, so a suggested
/// command never carries shell metacharacters.
pub(super) fn github_pull_request_target(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    if env("GITHUB_ACTIONS").as_deref() != Some("true") {
        return None;
    }
    let target = env("GITHUB_BASE_REF")?;
    plain_branch_name(&target).then_some(target)
}

fn plain_branch_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(['-', '/', '.'])
        && !name.ends_with(['/', '.'])
        && !name.contains("..")
        && !name.contains("//")
        && name
            .chars()
            .all(|cell| cell.is_ascii_alphanumeric() || matches!(cell, '-' | '_' | '.' | '/'))
}

/// The stderr note for a default base that is not the pull request's target
/// branch. `None` when the base already is that branch (`origin/<target>` or
/// the local `<target>`). `target_fetched` says whether `origin/<target>`
/// resolves here; when it does not, the note also names the fetch.
pub(super) fn default_base_mismatch_note(
    target: &str,
    default_base: &str,
    target_fetched: bool,
) -> Option<String> {
    if default_base == format!("origin/{target}") || default_base == target {
        return None;
    }
    let fetch = if target_fetched {
        String::new()
    } else {
        format!("`{}`, then ", target_fetch_command(target))
    };
    Some(format!(
        "ripr: this pull request merges into `{target}` (GITHUB_BASE_REF), but the default \
         base is `{default_base}`, so the diff can include commits that are not in this pull \
         request. Run {fetch}`ripr check --base origin/{target}` to compare against the \
         branch it merges into."
    ))
}

/// The sentence appended to an unresolved-default-base refusal in a
/// pull-request job: the fetch and `--base` for the branch it merges into.
pub(super) fn unresolved_default_base_hint(target: &str) -> String {
    format!(
        " This pull request merges into `{target}` (GITHUB_BASE_REF): fetch it with \
         `{}` and pass `--base origin/{target}`.",
        target_fetch_command(target)
    )
}

/// The fetch that makes `origin/<target>` resolve. It names the destination
/// ref explicitly: a plain `git fetch origin <target>` only writes
/// `FETCH_HEAD` when the remote's fetch refspec does not cover the branch, as
/// in a `--single-branch` or shallow CI checkout.
fn target_fetch_command(target: &str) -> String {
    format!("git fetch origin +refs/heads/{target}:refs/remotes/origin/{target}")
}

#[cfg(test)]
#[path = "check_pr_target_tests.rs"]
mod tests;
