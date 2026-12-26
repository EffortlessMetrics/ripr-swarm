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
fn declines_review_counterexamples() {
    let old = "  return hash === \"\" ? \"\" : \"#\" + hash;";
    let new = "  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;";
    let guard = "  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n";
    let cases: Vec<(String, usize, String, String)> = vec![
        // The string "null" is truthy, not nullish.
        (
            "export function label(hash?: string): string {\n  if (!hash) {\n    return \"none\";\n  }\n  return hash === \"null\" ? \"Stryker was here!\" : \"#\" + hash;\n}\n".to_string(),
            5,
            "  return hash === \"null\" ? \"\" : \"#\" + hash;".into(),
            "  return hash === \"null\" ? \"Stryker was here!\" : \"#\" + hash;".into(),
        ),
        // A compound condition is not the guard-decided comparison.
        (
            format!("export function label(hash?: string, enabled?: boolean): string {{\n{guard}  return enabled || hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}}\n"),
            5,
            "  return enabled || hash === \"\" ? \"\" : \"#\" + hash;".into(),
            "  return enabled || hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;".into(),
        ),
        // A same-line write before the condition voids the facts.
        (
            format!("export function label(hash?: string): string {{\n{guard}  hash = \"\"; return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}}\n"),
            5,
            "  hash = \"\"; return hash === \"\" ? \"\" : \"#\" + hash;".into(),
            "  hash = \"\"; return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;".into(),
        ),
        // A receiver reassignment voids member facts.
        (
            "export function label(parsed: { hash: string }): string {\n  if (!parsed.hash || parsed.hash === \"#\") {\n    return \"none\";\n  }\n  parsed = { hash: \"\" };\n  return parsed.hash === \"\" ? \"Stryker was here!\" : \"#\" + parsed.hash;\n}\n".into(),
            6,
            "  return parsed.hash === \"\" ? \"\" : \"#\" + parsed.hash;".into(),
            "  return parsed.hash === \"\" ? \"Stryker was here!\" : \"#\" + parsed.hash;".into(),
        ),
        // `returnValue()` is not an early exit.
        (
            "export function label(hash?: string): string {\n  if (!hash || hash === \"#\") returnValue();\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}\n".into(),
            3,
            old.into(),
            new.into(),
        ),
        // A logical assignment between guard and ternary voids the facts.
        (
            format!("export function label(hash?: string): string {{\n{guard}  hash &&= \"\";\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}}\n"),
            6,
            old.into(),
            new.into(),
        ),
        // A commented-out guard is not a guard.
        (
            "export function label(hash?: string): string {\n  /*\n  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n  */\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}\n".into(),
            7,
            old.into(),
            new.into(),
        ),
        // A guard that is the braceless body of an outer if is conditional.
        (
            "export function label(hash?: string, enabled?: boolean): string {\n  if (enabled)\n  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}\n".into(),
            6,
            old.into(),
            new.into(),
        ),
        // An intervening call may write the variable through a closure.
        (
            format!("export function label(hash?: string): string {{\n{guard}  reset();\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}}\n"),
            6,
            old.into(),
            new.into(),
        ),
        // A one-line block that does not exit is not an early-exit guard.
        (
            "export function label(hash?: string): string {\n  if (!hash || hash === \"#\") { hash = \"x\"; }\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}\n".into(),
            3,
            old.into(),
            new.into(),
        ),
    ];
    for (source, line, old_line, new_line) in &cases {
        assert!(
            guard_decided_condition(source, 1, *line, old_line, new_line).is_none(),
            "accepted: {source}"
        );
    }
    // A U+00A0 separator after `return` must not panic and stays decided.
    let nbsp = format!(
        "export function label(hash?: string): string {{\n{guard}  return\u{a0}hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}}\n"
    );
    assert!(
        guard_decided_condition(
            &nbsp,
            1,
            5,
            "  return\u{a0}hash === \"\" ? \"\" : \"#\" + hash;",
            "  return\u{a0}hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;",
        )
        .is_some()
    );
}

#[test]
fn declines_comparison_destructuring_and_conditional_call_shapes() {
    // Regression (#20073 review): a loose comparison is not the bare
    // variable on its right, a destructuring write still writes, and a
    // call sharing a control line still runs. Each shape must decline.
    let cases: Vec<(String, usize, String, String)> = vec![
        // `n >= limit` is not bare `limit`; a `!limit` guard decides
        // nothing about the comparison.
        (
            "export function label(n: number, limit: number): string {\n  if (!limit) {\n    return \"none\";\n  }\n  return n >= limit ? \"big\" : \"Stryker was here!\";\n}\n".into(),
            5,
            "  return n >= limit ? \"big\" : \"small\";".into(),
            "  return n >= limit ? \"big\" : \"Stryker was here!\";".into(),
        ),
        // `x == hash` is not bare `hash`; a `!hash` guard decides nothing
        // about the comparison.
        (
            "export function label(x: string, hash?: string): string {\n  if (!hash) {\n    return \"none\";\n  }\n  return x == hash ? \"eq\" : \"Stryker was here!\";\n}\n".into(),
            5,
            "  return x == hash ? \"eq\" : \"ne\";".into(),
            "  return x == hash ? \"eq\" : \"Stryker was here!\";".into(),
        ),
        // A parenthesized destructuring write rebinds the variable.
        (
            "export function label(hash?: string, source: { hash: string }): string {\n  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n  ({ hash } = source);\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}\n".into(),
            6,
            "  return hash === \"\" ? \"\" : \"#\" + hash;".into(),
            "  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;".into(),
        ),
        // A dotted destructuring write rebinds the member.
        (
            "export function label(parsed: { hash: string }, pair: string[]): string {\n  if (!parsed.hash || parsed.hash === \"#\") {\n    return \"none\";\n  }\n  [parsed.hash] = pair;\n  return parsed.hash === \"\" ? \"Stryker was here!\" : \"#\" + parsed.hash;\n}\n".into(),
            6,
            "  return parsed.hash === \"\" ? \"\" : \"#\" + parsed.hash;".into(),
            "  return parsed.hash === \"\" ? \"Stryker was here!\" : \"#\" + parsed.hash;".into(),
        ),
        // A call on the same line as a control condition may write the
        // variable through a closure.
        (
            "export function label(hash?: string, flag?: boolean): string {\n  if (!hash || hash === \"#\") {\n    return \"none\";\n  }\n  if (flag) reset();\n  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;\n}\n".into(),
            6,
            "  return hash === \"\" ? \"\" : \"#\" + hash;".into(),
            "  return hash === \"\" ? \"Stryker was here!\" : \"#\" + hash;".into(),
        ),
    ];
    for (source, line, old_line, new_line) in &cases {
        assert!(
            guard_decided_condition(source, 1, *line, old_line, new_line).is_none(),
            "accepted: {source}"
        );
    }
    // Control: a bare variable the guard decides still reads decided.
    let bare = "export function label(hash?: string): string {\n  if (!hash) {\n    return \"none\";\n  }\n  const out = hash ? \"yes\" : \"Stryker was here!\";\n  return out;\n}\n";
    assert!(
        guard_decided_condition(
            bare,
            1,
            5,
            "  const out = hash ? \"no\" : \"Stryker was here!\";",
            "  const out = hash ? \"yes\" : \"Stryker was here!\";",
        )
        .is_none(),
        "live-arm edit on a bare decided condition must decline"
    );
    assert!(
        guard_decided_condition(
            bare,
            1,
            5,
            "  const out = hash ? \"yes\" : \"gone\";",
            "  const out = hash ? \"yes\" : \"Stryker was here!\";",
        )
        .is_some(),
        "dead-arm edit on a bare decided condition must still read decided"
    );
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
