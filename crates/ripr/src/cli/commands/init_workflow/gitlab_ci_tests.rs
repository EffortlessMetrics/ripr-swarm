#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "cli"))]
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
