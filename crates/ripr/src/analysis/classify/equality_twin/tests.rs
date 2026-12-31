use super::{graded_as_assert_eq, names_a_local_of_two_blocks};
use crate::analysis::classify::owner_pin::equality_condition_operands;
use crate::analysis::extract::classify_assertion;
use crate::analysis::extract::classify_err_return_guard_twin;
use crate::analysis::facts::OracleFact;
use crate::domain::{OracleKind, OracleStrength};

fn read(text: &str) -> OracleFact {
    let class = classify_assertion(text);
    OracleFact {
        line: 7,
        text: text.to_string(),
        kind: class.kind,
        strength: class.strength,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    }
}

/// Guard paths grade the synthetic `assert!` twin with `classify_err_return_guard_twin`.
fn read_guard_twin(text: &str) -> OracleFact {
    let class = classify_err_return_guard_twin(text);
    OracleFact {
        line: 7,
        text: text.to_string(),
        kind: class.kind,
        strength: class.strength,
        observed_tokens: Vec::new(),
        ok_value_observed: None,
    }
}

#[test]
fn a_lone_equality_is_graded_as_its_assert_eq_twin() -> Result<(), String> {
    for text in [
        "assert!(price(50) == 3);",
        "assert!(3 == price(50));",
        "assert!(price(50) == 3, \"price is {}\", 3);",
        "assert!(price(50) == Some(3));",
    ] {
        let extracted = read(text);
        assert_eq!(
            extracted.strength,
            OracleStrength::Strong,
            "extractor: {text}"
        );
        assert_ne!(
            extracted.kind,
            OracleKind::RelationalCheck,
            "extractor: {text}"
        );
        let [left, right] =
            equality_condition_operands(text).ok_or_else(|| format!("operands: {text}"))?;
        let twin = classify_assertion(&format!("assert_eq!({left}, {right});"));
        assert_eq!(extracted.kind, twin.kind, "assert_eq twin kind: {text}");
        assert_eq!(
            extracted.strength, twin.strength,
            "assert_eq twin strength: {text}"
        );
        assert_eq!(
            graded_as_assert_eq(&extracted),
            None,
            "already strong: {text}"
        );
        assert_eq!((extracted.line, extracted.text.as_str()), (7, text));
    }
    Ok(())
}

/// The extractor gives a terminal guard the relational grade of its `assert!` twin.
#[test]
fn a_terminal_guard_is_graded_as_its_assert_eq_twin() {
    let twin = "assert!(price(50) == 3);";
    let guard = |text: &str| OracleFact {
        text: text.to_string(),
        ..read_guard_twin(twin)
    };
    let graded = graded_as_assert_eq(&guard(
        "if price(50) != 3 { return Err(\"other\".into()); }",
    ));
    assert_eq!(
        graded.map(|fact| fact.strength),
        Some(OracleStrength::Strong)
    );
    // This one fails when the value is 3.
    let opposite = guard("if price(50) == 3 { return Err(\"other\".into()); }");
    assert_eq!(graded_as_assert_eq(&opposite), None);
}

#[test]
fn another_condition_keeps_its_grade() {
    for text in [
        "assert!(price(50) != 3);",
        "assert!(price(50) >= 3);",
        "assert!(!(price(50) == 3));",
        "assert!(price(50) == 3 || true);",
        "assert!(price(50) == 3 && ready());",
        // Both sides are one expression, so the comparison always holds.
        "assert!(price(50) == price(50));",
        "assert!(price(50) > 2);",
        "assert_eq!(price(50), 3);",
    ] {
        assert_eq!(graded_as_assert_eq(&read(text)), None, "{text}");
    }
}

#[test]
fn a_local_bound_in_two_blocks_is_no_certain_result() {
    let check = read("assert!(got == 1);");
    for (body, two) in [
        ("{ let got = 1; assert!(got == 1); } let got = f(5);", true),
        (
            "let got = f(5); let g = |got: i32| assert!(got == 1);",
            true,
        ),
        ("let got = f(5); assert!(got == 1);", false),
        // The name holds one call after another in the same block.
        (
            "let got = f(4); assert!(got == 1); let got = f(5); assert!(got == 1);",
            false,
        ),
        (
            "{ let other = 1; } let got = f(5); assert!(got == 1);",
            false,
        ),
    ] {
        let test = format!("fn t() {{ {body} }}");
        assert_eq!(names_a_local_of_two_blocks(&check, &test), two, "{body}");
    }
}
