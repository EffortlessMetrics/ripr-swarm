use super::graded_as_assert_eq;
use crate::analysis::extract::classify_assertion;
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

#[test]
fn a_lone_equality_is_graded_as_its_assert_eq_twin() -> Result<(), String> {
    for text in [
        "assert!(price(50) == 3);",
        "assert!(3 == price(50));",
        "assert!(price(50) == 3, \"price is {}\", 3);",
        "assert!(price(50) == Some(3));",
        "if price(50) != 3 { return Err(\"other\".into()); }",
    ] {
        let before = read(text);
        assert_eq!(before.kind, OracleKind::RelationalCheck, "premise: {text}");
        let graded = graded_as_assert_eq(&before).ok_or_else(|| format!("graded: {text}"))?;
        assert_eq!(graded.strength, OracleStrength::Strong, "{text}");
        assert_ne!(graded.kind, OracleKind::RelationalCheck, "{text}");
        assert_eq!((graded.line, graded.text.as_str()), (7, text));
    }
    Ok(())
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
