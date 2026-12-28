#![cfg(not(ripr_lib_test_skip = "analysis::language::python"))]
use super::*;

#[test]
fn a_removed_or_added_additive_call_term_is_read() {
    let old = "    return {\"total_cents\": total + shipping_fee(subtotal_cents)}";
    let new = "    return {\"total_cents\": total}";
    let term = changed_call_term(old, new);
    assert_eq!(
        term,
        Some(CallTerm {
            callee: "shipping_fee",
            arguments: vec!["subtotal_cents"],
            text: "shipping_fee(subtotal_cents)",
        })
    );
    assert_eq!(changed_call_term(new, old), term);
    assert!(changed_call_term("    return a - fee(x, 2)", "    return a").is_some());
}

#[test]
fn a_term_whose_removal_changes_the_rest_of_the_expression_is_not_read() {
    // Precedence: `x - f(y) * 2` without `- f(y)` is `x * 2`.
    assert_eq!(
        changed_call_term("    return x - f(y) * 2", "    return x * 2"),
        None
    );
    // A unary sign is not an additive term.
    assert_eq!(changed_call_term("    return -f(y)", "    return "), None);
    // A changed argument is not a removed term.
    assert_eq!(
        changed_call_term("    return x + f(y)", "    return x + f(z)"),
        None
    );
    // A method call or a nested call chain is not a bare callee.
    assert_eq!(
        changed_call_term("    return x + a.f(y)", "    return x"),
        None
    );
    assert_eq!(
        changed_call_term("    return x + f(y)(z)", "    return x"),
        None
    );
    // The next line may hold a higher-precedence operator.
    assert_eq!(
        changed_call_term("    return (x + f(y)", "    return (x"),
        None
    );
    assert_eq!(
        changed_call_term("    return x + f(y) \\", "    return x \\"),
        None
    );
    // Inside a string or a comment the term is not code.
    assert_eq!(
        changed_call_term("    return \"x + f(y), ok\"", "    return \"x, ok\""),
        None
    );
    assert_eq!(
        changed_call_term("    return x  # x + f(y)", "    return x  # x"),
        None
    );
    // A default value is read in the enclosing scope.
    assert_eq!(
        changed_call_term("def g(x, y=B + f(x)):", "def g(x, y=B):"),
        None
    );
    assert_eq!(changed_call_term("    raise -f(y)", "    raise "), None);
}

#[test]
fn a_keyword_in_a_docstring_or_comment_is_not_code() {
    let text = "def quote(s):\n    \"\"\"Total for an order.\"\"\"\n    # lambda for later\n    return s\n";
    assert!(!code_mentions(text, "for"));
    assert!(!code_mentions(text, "lambda"));
    assert!(code_mentions("    return [s for s in x]\n", "for"));
    assert!(code_mentions("    return (y := s)\n", ":="));
    assert!(!code_mentions("    return before\n", "for"));
}

#[test]
fn integer_zero_only() {
    assert!(is_zero("0"));
    assert!(!is_zero("0.0"));
    assert!(!is_zero("499"));
}

/// How the added `fee(subtotal)` term of `order` reads under these test files.
fn added_fee_class(files: &[(&str, &str)]) -> Result<crate::domain::ExposureClass, String> {
    use super::super::owners_tests::{extract_owners, extract_tests};
    use std::path::Path;

    let source = "FREE = 5000\nFLAT = 700\n\n\ndef fee(subtotal):\n    if subtotal >= FREE:\n        return 0\n    return FLAT\n\n\ndef order(subtotal):\n    return subtotal\n";
    let file = Path::new("shop.py");
    let read = |(name, body): &(&str, &str)| {
        let test = format!("from shop import order\n\n\ndef test_order():\n    {body}\n");
        extract_tests(Path::new(name), &test)
    };
    let tests: Vec<_> = files.iter().flat_map(read).collect();
    super::super::classify::classify_change_with_source(
        file,
        12,
        "    return subtotal",
        Some("    return subtotal + fee(subtotal)"),
        &extract_owners(file, source),
        &tests,
        Some(source),
    )
    .map(|finding| finding.class)
    .ok_or("the removed term must produce a finding".to_string())
}

/// A call beside the strong assertion on a `;`-joined line is read as on its
/// own line: its result is dropped, so its input shows nothing (#21506).
#[test]
fn a_call_joined_to_a_strong_assertion_is_not_observed_by_it() -> Result<(), String> {
    use crate::domain::ExposureClass::{Exposed, WeaklyExposed};

    for (body, class) in [
        ("order(100); assert order(6000) == 6000", WeaklyExposed),
        (
            "assert order(6000) == 6000; assert order(100) == 800",
            Exposed,
        ),
        (
            "out = order(100); assert out == 800; assert order(6000) == 6000",
            Exposed,
        ),
        (
            "out: int = order(7000); assert out == 7000; assert order(6000) == 6000",
            WeaklyExposed,
        ),
    ] {
        for body in [body.to_string(), body.replace("; ", "\n    ")] {
            let read = added_fee_class(&[("tests/test_shop.py", &body)])?;
            assert_eq!(read, class, "{body}");
        }
    }
    Ok(())
}

#[test]
fn a_call_is_looked_up_in_its_own_file() -> Result<(), String> {
    let read = added_fee_class(&[
        (
            "tests/test_a.py",
            "order(1000000000); assert order(6000) == 6000",
        ),
        ("tests/test_b.py", "assert order(100) == 800"),
    ])?;
    assert_eq!(read, crate::domain::ExposureClass::Exposed);
    Ok(())
}
