//! #17756: a bare `ripr check` in a GitHub Actions pull-request job or a
//! GitLab merge-request pipeline keeps its repository default base, but names
//! the branch the request merges into when that is not the base it compared
//! against.
//!
//! The default base (`origin/HEAD`, then `origin/main`, ...) is the right
//! comparison for a request into the default branch. A request into
//! `develop` or `release/x` merges into another branch, so the default diff
//! also holds that branch's own commits. The default stays unchanged, because
//! an environment-driven base would make the same command analyze a different
//! range on a developer machine and in CI. Instead `check` says which branch
//! the request targets and the `--base` that compares against it, and a
//! refusal for an unresolved default base names the fetch that brings it in.

/// The branch a CI review job merges into, and where it was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ReviewTarget {
    pub(super) branch: String,
    /// `pull request` (GitHub) or `merge request` (GitLab).
    request: &'static str,
    /// The CI variable the branch came from, named in every message.
    variable: &'static str,
}

/// The branch the current CI review job merges into:
/// - GitHub Actions (`GITHUB_ACTIONS=true`): `GITHUB_BASE_REF`, which is
///   empty for push and merge-queue events;
/// - GitLab CI (`GITLAB_CI=true`, #18115): `CI_MERGE_REQUEST_TARGET_BRANCH_NAME`,
///   which is set only in merge-request pipelines.
///
/// `None` outside those jobs and for a value outside the plain branch-name
/// characters, so a suggested command never carries shell metacharacters.
pub(super) fn ci_review_target(env: impl Fn(&str) -> Option<String>) -> Option<ReviewTarget> {
    const PROVIDERS: [(&str, &str, &str); 2] = [
        ("GITHUB_ACTIONS", "GITHUB_BASE_REF", "pull request"),
        (
            "GITLAB_CI",
            "CI_MERGE_REQUEST_TARGET_BRANCH_NAME",
            "merge request",
        ),
    ];
    PROVIDERS
        .iter()
        .find(|(marker, _, _)| env(marker).as_deref() == Some("true"))
        .and_then(|&(_, variable, request)| {
            let branch = env(variable)?;
            plain_branch_name(&branch).then_some(ReviewTarget {
                branch,
                request,
                variable,
            })
        })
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

/// The stderr note for a default base that is not the request's target
/// branch. `None` when the base already is that branch (`origin/<target>` or
/// the local `<target>`). `target_fetched` says whether `origin/<target>`
/// resolves here; when it does not, the note also names the fetch.
pub(super) fn default_base_mismatch_note(
    target: &ReviewTarget,
    default_base: &str,
    target_fetched: bool,
) -> Option<String> {
    let ReviewTarget {
        branch,
        request,
        variable,
    } = target;
    if default_base == format!("origin/{branch}") || default_base == branch {
        return None;
    }
    let fetch = if target_fetched {
        String::new()
    } else {
        format!("`{}`, then ", target_fetch_command(branch))
    };
    Some(format!(
        "ripr: this {request} merges into `{branch}` ({variable}), but the default \
         base is `{default_base}`, so the diff can include commits that are not in this \
         {request}. Run {fetch}`ripr check --base origin/{branch}` to compare against the \
         branch it merges into."
    ))
}

/// The sentence appended to an unresolved-default-base refusal in a CI
/// review job: the fetch and `--base` for the branch it merges into.
pub(super) fn unresolved_default_base_hint(target: &ReviewTarget) -> String {
    let ReviewTarget {
        branch,
        request,
        variable,
    } = target;
    format!(
        " This {request} merges into `{branch}` ({variable}): fetch it with \
         `{}` and pass `--base origin/{branch}`.",
        target_fetch_command(branch)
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
