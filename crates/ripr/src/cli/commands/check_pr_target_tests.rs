use super::{
    ReviewTarget, ci_review_target, default_base_mismatch_note, unresolved_default_base_hint,
};

fn github_pull_request_target(env: impl Fn(&str) -> Option<String>) -> Option<String> {
    ci_review_target(env).map(|target| target.branch)
}

fn github(branch: &str) -> ReviewTarget {
    ReviewTarget {
        branch: branch.to_string(),
        request: "pull request",
        variable: "GITHUB_BASE_REF",
    }
}

fn env_of(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let owned: Vec<(String, String)> = pairs
        .iter()
        .map(|(key, value)| ((*key).to_string(), (*value).to_string()))
        .collect();
    move |name| {
        owned
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.clone())
    }
}

#[test]
fn pull_request_target_is_read_only_inside_a_github_actions_pull_request_job() {
    assert_eq!(
        github_pull_request_target(env_of(&[
            ("GITHUB_ACTIONS", "true"),
            ("GITHUB_BASE_REF", "release/1.2"),
        ])),
        Some("release/1.2".to_string())
    );
    // Outside Actions the variable is not trusted as a pull request target.
    assert_eq!(
        github_pull_request_target(env_of(&[("GITHUB_BASE_REF", "develop")])),
        None
    );
    assert_eq!(
        github_pull_request_target(env_of(&[
            ("GITHUB_ACTIONS", "false"),
            ("GITHUB_BASE_REF", "develop"),
        ])),
        None
    );
    // Push and merge-queue events set it empty.
    assert_eq!(
        github_pull_request_target(env_of(&[
            ("GITHUB_ACTIONS", "true"),
            ("GITHUB_BASE_REF", ""),
        ])),
        None
    );
    assert_eq!(
        github_pull_request_target(env_of(&[("GITHUB_ACTIONS", "true")])),
        None
    );
}

#[test]
fn pull_request_target_refuses_names_a_suggested_command_could_not_quote() {
    for unsafe_name in [
        "main; rm -rf /",
        "$(id)",
        "dev`x`",
        "-delete",
        "a..b",
        "/abs",
        "trailing/",
        "two words",
    ] {
        assert_eq!(
            github_pull_request_target(env_of(&[
                ("GITHUB_ACTIONS", "true"),
                ("GITHUB_BASE_REF", unsafe_name),
            ])),
            None,
            "{unsafe_name}"
        );
    }
}

#[test]
fn mismatch_note_names_the_target_base_only_when_the_default_differs() {
    assert_eq!(
        default_base_mismatch_note(&github("main"), "origin/main", true),
        None
    );
    assert_eq!(
        default_base_mismatch_note(&github("main"), "main", false),
        None
    );

    let note =
        default_base_mismatch_note(&github("develop"), "origin/main", true).unwrap_or_default();
    assert!(
        note.contains("merges into `develop` (GITHUB_BASE_REF)"),
        "{note}"
    );
    assert!(note.contains("the default base is `origin/main`"), "{note}");
    assert!(
        note.contains("`ripr check --base origin/develop`"),
        "{note}"
    );
    assert!(!note.contains("git fetch"), "{note}");

    let unfetched =
        default_base_mismatch_note(&github("develop"), "origin/main", false).unwrap_or_default();
    assert!(
        unfetched
            .contains("Run `git fetch origin +refs/heads/develop:refs/remotes/origin/develop`, then `ripr check --base origin/develop`"),
        "{unfetched}"
    );
}

#[test]
fn unresolved_hint_names_the_fetch_and_base_for_the_target() {
    let hint = unresolved_default_base_hint(&github("release/1.2"));
    assert!(hint.starts_with(' '), "{hint}");
    assert!(
        hint.contains("`git fetch origin +refs/heads/release/1.2:refs/remotes/origin/release/1.2`"),
        "{hint}"
    );
    assert!(hint.contains("`--base origin/release/1.2`"), "{hint}");
}

#[test]
fn merge_request_target_is_read_only_inside_a_gitlab_merge_request_pipeline() {
    let target = ci_review_target(env_of(&[
        ("GITLAB_CI", "true"),
        ("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", "develop"),
    ]));
    assert_eq!(
        target,
        Some(ReviewTarget {
            branch: "develop".to_string(),
            request: "merge request",
            variable: "CI_MERGE_REQUEST_TARGET_BRANCH_NAME",
        })
    );
    // Outside GitLab CI the variable is not trusted.
    assert_eq!(
        ci_review_target(env_of(&[(
            "CI_MERGE_REQUEST_TARGET_BRANCH_NAME",
            "develop"
        )])),
        None
    );
    // Branch and tag pipelines leave it unset; a GitHub job ignores it.
    assert_eq!(ci_review_target(env_of(&[("GITLAB_CI", "true")])), None);
    assert_eq!(
        ci_review_target(env_of(&[
            ("GITHUB_ACTIONS", "true"),
            ("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", "develop"),
        ])),
        None
    );
    // The same plain-branch-name filter applies.
    assert_eq!(
        ci_review_target(env_of(&[
            ("GITLAB_CI", "true"),
            ("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", "$(id)"),
        ])),
        None
    );
}

#[test]
fn merge_request_messages_name_the_gitlab_variable_and_request_kind() -> Result<(), String> {
    let target = ci_review_target(env_of(&[
        ("GITLAB_CI", "true"),
        ("CI_MERGE_REQUEST_TARGET_BRANCH_NAME", "release/2"),
    ]))
    .ok_or("GitLab merge-request target")?;
    let note = default_base_mismatch_note(&target, "origin/main", true).unwrap_or_default();
    assert!(
        note.contains(
            "this merge request merges into `release/2` (CI_MERGE_REQUEST_TARGET_BRANCH_NAME)"
        ),
        "{note}"
    );
    assert!(note.contains("not in this merge request"), "{note}");
    assert!(!note.contains("GITHUB_BASE_REF"), "{note}");
    let hint = unresolved_default_base_hint(&target);
    assert!(
        hint.starts_with(
            " This merge request merges into `release/2` (CI_MERGE_REQUEST_TARGET_BRANCH_NAME):"
        ),
        "{hint}"
    );
    Ok(())
}
