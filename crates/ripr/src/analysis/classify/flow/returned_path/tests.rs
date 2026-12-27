#![cfg(not(ripr_lib_test_skip = "analysis::classify::flow"))]
use super::super::tests::{probe, tail_owner};
use super::*;
use crate::domain::ProbeFamily;

fn condition(body: &str, expression: &str, line: usize) -> Option<(usize, String)> {
    let owner = tail_owner(body);
    condition_selects_variant(
        &probe(ProbeFamily::Predicate, expression, line),
        Some(&owner),
    )
    .map(|fact| (fact.line, fact.text))
}

fn changed(body: &str, expression: &str, line: usize) -> Option<(usize, String)> {
    let owner = tail_owner(body);
    let mut probe = probe(ProbeFamily::ReturnValue, expression, line);
    probe.after = Some(expression.to_string());
    changed_variant_returned(&probe, Some(&owner)).map(|fact| (fact.line, fact.text))
}

#[test]
fn a_condition_over_variants_on_their_own_lines_names_the_variant_it_returns() {
    let chain = "pub fn tier(n: u32) -> Tier {\n    if n > 9 {\n        Tier::Gold\n    } else if n > 5 {\n        Tier::Silver\n    } else {\n        Tier::Bronze\n    }\n}";
    assert_eq!(
        condition(chain, "n > 9", 2),
        Some((3, "Tier::Gold".to_string()))
    );
    assert_eq!(
        condition(chain, "n > 5", 4),
        Some((5, "Tier::Silver".to_string()))
    );
    // The probe names another line's condition.
    assert_eq!(condition(chain, "n > 5", 2), None);
}

#[test]
fn a_condition_whose_arms_may_agree_or_do_more_is_not_read() {
    for arms in [
        ("Tier::Gold", "Tier::Gold"),
        ("Tier::Gold", "crate::Tier::Gold"),
        // A constant, or a binding, may hold the variant.
        ("Tier::Gold", "Tier::DEFAULT"),
        ("Tier::Gold", "fallback"),
        ("Tier::DEFAULT", "Tier::Gold"),
        ("log();\n        Tier::Gold", "Tier::Silver"),
        ("Tier::Gold", "log();\n        Tier::Silver"),
    ] {
        let body = format!(
            "pub fn tier(n: u32) -> Tier {{\n    if n > 9 {{\n        {}\n    }} else {{\n        {}\n    }}\n}}",
            arms.0, arms.1
        );
        assert_eq!(condition(&body, "n > 9", 2), None, "{body}");
    }
    // The `if` is a statement: its value is not returned.
    let statement = "pub fn tier(n: u32) -> Tier {\n    let t = if n > 9 {\n        Tier::Gold\n    } else {\n        Tier::Silver\n    };\n    note(t)\n}";
    assert_eq!(condition(statement, "n > 9", 2), None);
}

#[test]
fn a_changed_variant_is_returned_only_from_a_returned_position() {
    let tail = "pub fn tier(n: u32) -> Tier {\n    note(n);\n    Tier::Gold\n}";
    assert_eq!(
        changed(tail, "Tier::Gold", 3),
        Some((3, "Tier::Gold".to_string()))
    );
    let arm = "pub fn tier(n: u32) -> Tier {\n    if n > 9 {\n        Tier::Gold\n    } else {\n        note(n);\n        Self::Silver\n    }\n}";
    assert_eq!(
        changed(arm, "Self::Silver", 6),
        Some((6, "Self::Silver".to_string()))
    );
    for (body, expression, line) in [
        // A constant is not a variant.
        ("pub fn cap() -> u32 {\n    Self::MAX\n}", "Self::MAX", 2),
        // An argument on a line of its own.
        (
            "pub fn tier(n: u32) -> Tier {\n    raise(\n        Tier::Gold\n    )\n}",
            "Tier::Gold",
            3,
        ),
        // The value of a closure and of an `async` block is not the owner's.
        (
            "pub fn tier() -> impl Fn() -> Tier {\n    || {\n        Tier::Gold\n    }\n}",
            "Tier::Gold",
            3,
        ),
        (
            "pub fn tier() -> impl Future<Output = Tier> {\n    async {\n        Tier::Gold\n    }\n}",
            "Tier::Gold",
            3,
        ),
    ] {
        assert_eq!(changed(body, expression, line), None, "{body}");
    }
}
