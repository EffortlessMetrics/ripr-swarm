#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::classify_assertion;
use crate::domain::{OracleKind, OracleStrength};

fn require_classification(
    text: &str,
    expected_kind: OracleKind,
    expected_strength: OracleStrength,
) -> Result<(), String> {
    let actual = classify_assertion(text);
    if actual.kind != expected_kind || actual.strength != expected_strength {
        return Err(format!(
            "{text}: expected {expected_kind:?}/{expected_strength:?}, got {:?}/{:?}",
            actual.kind, actual.strength
        ));
    }
    Ok(())
}

/// #20467: extractor keeps lone `assert!(lhs == concrete)` relational; promotion
/// to exact happens in `equality_twin` / owner-return admission, not here.
#[test]
fn assert_bang_enum_variant_equality_is_exact_value() -> Result<(), String> {
    let weak = (OracleKind::RelationalCheck, OracleStrength::Weak);
    for text in [
        "assert!(f(5) == std::cmp::Ordering::Greater);",
        "assert!(std::cmp::Ordering::Greater == f(5));",
        "assert!(f(5) == MyEnum::Active);",
        "assert!(f(5) == 7);",
        "assert!(Ordering::Less == f(5));",
        "assert!(f(5) == None);",
        "assert!(Some(3) == f(5));",
        "assert!((f(5) == 7));",
    ] {
        require_classification(text, weak.0.clone(), weak.1.clone())?;
    }
    for text in [
        "assert!(score == 4);",
        r#"assert!(x == ".any(|l| l == 1");"#,
        "assert!(plus(Money(2), Money(2)).0 == 4);",
        "assert!(score == 4 && matches!(r, Err(E::Bad)) != true);",
        "assert!(!matches!(r, Err(E::Bad)) && score == 4);",
        "assert!(f(5) != std::cmp::Ordering::Less);",
        "assert!(f(5) == other_fn(5));",
        "assert!(f(5) == std::cmp::Ordering::Greater || flag);",
        "assert!(!(f(5) == std::cmp::Ordering::Less));",
        "assert!(f(5) == expected);",
        "assert!(a == b || c == d);",
        "assert!(f(Mode::Fast) == other_fn(5));",
        "assert!(f(Mode::Fast) == expected);",
        "assert!(Some(f(Mode::Fast)) == g(5));",
        "assert!(decode(input) == expected_for(Mode::Fast));",
        "assert!(ready || { debug_assert!(score() == 7); fallback() });",
        "assert!((a == 1 || b == 2));",
    ] {
        require_classification(text, weak.0.clone(), weak.1.clone())?;
    }
    require_classification(
        "assert!(it.size_hint().1 == Some(3));",
        weak.0.clone(),
        weak.1.clone(),
    )?;
    require_classification("assert!(weight(4) == 12);", weak.0.clone(), weak.1.clone())?;
    Ok(())
}
