#![cfg(not(ripr_lib_test_skip = "analysis::language::typescript"))]
use super::guard_decided_guard::guard_decided_condition;

const SOURCE: &str = "export function label(hash?: string): string {\n  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}\n";

#[test]
fn decides_the_dead_arm_past_the_full_guard() {
    let found = guard_decided_condition(
        SOURCE,
        1,
        5,
        "  return hash === \"\" ? \"\" : \"#\" + hash;",
        "  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;",
    );
    assert_eq!(
        found.map(|found| (found.condition, found.guard, found.decided)),
        Some((
            "hash === \"\"".to_string(),
            "!hash || hash === \"#\"".to_string(),
            false
        )),
        "guard-decided ternary not read"
    );
}

#[test]
fn declines_when_the_guard_does_not_decide_the_condition() {
    let source = "export function label(hash?: string): string {\n  if (!hash) {\n    return \"none\";\n  }\n  return hash === \"#\" ? \"tag\" : \"#\" + hash;\n}\n";
    assert!(
        guard_decided_condition(
            source,
            1,
            5,
            "  return hash === \"#\" ? \"other\" : \"#\" + hash;",
            "  return hash === \"#\" ? \"tag\" : \"#\" + hash;",
        )
        .is_none()
    );
}

#[test]
fn declines_after_a_reassignment_and_without_an_early_exit() {
    // A reassignment between guard and ternary voids the guard's facts.
    let reassigned = "export function label(hash?: string): string {\n  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n  hash = \"\";\n  return hash === \"\" ? \"x\" : \"#\" + hash;\n}\n";
    assert!(
        guard_decided_condition(
            reassigned,
            1,
            6,
            "  return hash === \"\" ? \"\" : \"#\" + hash;",
            "  return hash === \"\" ? \"x\" : \"#\" + hash;",
        )
        .is_none()
    );
    // A guard whose body does not early-exit decides nothing past it.
    let no_exit = "export function label(hash?: string): string {\n  if (!hash || hash === \"#\") {\n    hash = \"x\";\n  }\n  return hash === \"\" ? \"x\" : \"#\" + hash;\n}\n";
    assert!(
        guard_decided_condition(
            no_exit,
            1,
            5,
            "  return hash === \"\" ? \"\" : \"#\" + hash;",
            "  return hash === \"\" ? \"x\" : \"#\" + hash;",
        )
        .is_none()
    );
}

fn source_with(new_line: &str) -> String {
    format!(
        "export function label(hash?: string): string {{\n  if (!hash || hash === \"#\") {{\n    return \"none\";\n  }}\n  return {new_line};\n}}\n"
    )
}

#[test]
fn declines_a_flipped_condition_that_takes_the_live_arm() {
    // Old `hash === ""` is always false past the guard, so `"#"+hash` runs.
    // New `hash !== ""` is always true past the guard, so `""` runs: an
    // input like "abc" discriminates ("#abc" vs "").
    let new = "hash !== \"\" ? \"\" : \"#\" + hash";
    assert!(
        guard_decided_condition(
            &source_with(new),
            1,
            5,
            "  return hash === \"\" ? \"\" : \"#\" + hash;",
            &format!("  return {new};"),
        )
        .is_none()
    );
}

#[test]
fn declines_a_reachable_literal_condition_replacement() {
    // `hash === "Stryker was here!"` is not decided past the guard; an
    // input equal to that literal takes the then arm.
    let new = "hash === \"Stryker was here!\" ? \"\" : \"#\" + hash";
    assert!(
        guard_decided_condition(
            &source_with(new),
            1,
            5,
            "  return hash === \"\" ? \"\" : \"#\" + hash;",
            &format!("  return {new};"),
        )
        .is_none()
    );
}

#[test]
fn keeps_a_same_decided_condition_replacement() {
    // `hash === "#"` is also always false past the guard, and `false`
    // likewise, so the dead-arm edit remains undecidable past the guard.
    for new in [
        "hash === \"#\" ? \"Stryker was here!\" : \"#\" + hash",
        "false ? \"Stryker was here!\" : \"#\" + hash",
    ] {
        assert!(
            guard_decided_condition(
                &source_with(new),
                1,
                5,
                "  return hash === \"\" ? \"\" : \"#\" + hash;",
                &format!("  return {new};"),
            )
            .is_some(),
            "{new}"
        );
    }
}

#[test]
fn declines_a_live_arm_edit() {
    assert!(
        guard_decided_condition(
            SOURCE,
            1,
            5,
            "  return hash === \"\" ? \"\" : \"#\" + hash;",
            "  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;",
        )
        .is_some()
    );
    let live = "export function label(hash?: string): string {\n  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n  return hash === \"\" ? \"\" : \"!\" + hash;\n}\n";
    assert!(
        guard_decided_condition(
            live,
            1,
            5,
            "  return hash === \"\" ? \"\" : \"#\" + hash;",
            "  return hash === \"\" ? \"\" : \"!\" + hash;",
        )
        .is_none()
    );
}
