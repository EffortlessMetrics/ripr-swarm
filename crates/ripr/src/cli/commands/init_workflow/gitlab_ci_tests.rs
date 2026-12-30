#![cfg(not(ripr_lib_test_skip = "cli"))]
use super::{generated_gitlab_ci_for_version, generated_gitlab_ci_yaml};

#[test]
fn generated_gitlab_ci_is_advisory_merge_request_only() {
    let yaml = generated_gitlab_ci_yaml();
    assert!(yaml.contains("allow_failure: true"));
    assert!(yaml.contains(r#"$CI_PIPELINE_SOURCE == "merge_request_event""#));
    assert!(yaml.contains("ripr check --root . --base"));
    assert!(!yaml.contains("ripr check --root . --head"));
    assert!(yaml.contains("ripr review-comments --root ."));
    assert!(yaml.contains("target/ripr/"));
    assert!(yaml.contains("CI_MERGE_REQUEST_TARGET_PROJECT_URL"));
    assert!(!yaml.contains("RIPR_GATE_MODE"));
    assert!(!yaml.contains("upload-sarif"));
}

#[test]
fn generated_gitlab_ci_substitutes_every_placeholder() {
    let yaml = generated_gitlab_ci_for_version("9.9.9");
    assert!(
        !yaml.contains("@RIPR_"),
        "unsubstituted placeholder:\n{yaml}"
    );
}

/// The pin comment sits inside `before_script` at list indentation and is a
/// complete sentence for both the released and fallback pins (#18051).
#[test]
fn generated_gitlab_ci_pin_comment_is_indented_and_complete() {
    let released = generated_gitlab_ci_for_version("0.10.0");
    assert!(
        released.contains(
            "    - mkdir -p target/ripr/pr target/ripr/review .ripr-ci-bin\n    # Pinned to the ripr that generated this pipeline.\n    - |\n      version=\"0.10.0\"\n"
        ),
        "released pin comment:\n{released}"
    );

    let latest = super::super::LATEST_RELEASED_VERSION;
    let fallback = generated_gitlab_ci_for_version("9.9.9");
    assert!(
        fallback.contains(&format!(
            "    - mkdir -p target/ripr/pr target/ripr/review .ripr-ci-bin\n    # Pinned to released ripr {latest}: this pipeline's generator, ripr 9.9.9, is unreleased.\n    - |\n      version=\"{latest}\"\n"
        )),
        "fallback pin comment:\n{fallback}"
    );

    for yaml in [&released, &fallback] {
        assert!(
            !yaml.contains("The steps below use"),
            "GitHub-only comment fragment leaked:\n{yaml}"
        );
        assert!(
            !yaml.lines().any(|line| line.starts_with("# Pinned")),
            "pin comment lost its list indentation:\n{yaml}"
        );
    }
}

/// #20374: ripr 0.10.0 rejects `review-comments --check-output`, so a
/// fallback pin must not pass it, while a generator that pins itself keeps
/// the handoff unchanged.
#[test]
fn generated_gitlab_ci_passes_check_output_only_to_its_own_release() {
    let latest = super::super::LATEST_RELEASED_VERSION;
    let review = |yaml: &str| {
        yaml.lines()
            .filter(|line| line.trim_start().starts_with("ripr review-comments "))
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("\n")
    };

    assert_eq!(
        review(&generated_gitlab_ci_for_version("9.9.9")),
        r#"ripr review-comments --root . --base "$base_ref" --head "$CI_COMMIT_SHA" --out target/ripr/review/comments.json"#
    );
    assert_eq!(
        review(&generated_gitlab_ci_for_version(latest)),
        r#"ripr review-comments --root . --base "$base_ref" --head "$CI_COMMIT_SHA" --check-output target/ripr/pr/check.json --out target/ripr/review/comments.json"#
    );
}
