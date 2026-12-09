#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "output"))]
use super::validate_preflight;
use serde_json::{Value, json};

fn preflight_with(recovery: Value) -> Value {
    let mut check = json!({
        "id": "git_head",
        "status": "needs_attention",
        "message": "Head ref is missing."
    });
    check["recovery_commands"] = recovery.clone();
    json!({
        "status": "needs_attention",
        "mode": "write",
        "checks": [check],
        "recovery_commands": recovery
    })
}

fn violations_for(recovery: Value) -> Vec<String> {
    let mut violations = Vec::new();
    validate_preflight(&preflight_with(recovery), &mut violations);
    violations
}

#[test]
fn preflight_accepts_well_formed_recovery_commands() {
    assert!(violations_for(json!(["git -C . rev-parse --verify HEAD"])).is_empty());
}

#[test]
fn preflight_rejects_malformed_recovery_commands() {
    for malformed in [json!([null]), json!([""]), json!([]), json!("not an array")] {
        let violations = violations_for(malformed.clone());
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("recovery_commands")),
            "{malformed} was accepted: {violations:?}"
        );
    }
}

#[test]
fn preflight_rejects_whitespace_only_recovery_command_entries() {
    // `""` is already covered above. Whitespace-only entries are a
    // distinct mutation of dropping `trim()` in `validate_recovery_fields`.
    for malformed in [json!(["   "]), json!(["\t"]), json!([" \n "])] {
        let violations = violations_for(malformed.clone());
        assert!(
            violations
                .iter()
                .any(|violation| violation.contains("recovery_commands")),
            "{malformed} was accepted: {violations:?}"
        );
    }
}

#[test]
fn preflight_rejects_non_string_recovery_guidance() {
    let mut preflight = preflight_with(json!(["git status"]));
    preflight["recovery_guidance"] = json!(7);
    let mut violations = Vec::new();
    validate_preflight(&preflight, &mut violations);
    assert!(
        violations
            .iter()
            .any(|violation| violation.contains("recovery_guidance")),
        "{violations:?}"
    );
}
