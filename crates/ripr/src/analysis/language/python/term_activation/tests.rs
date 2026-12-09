#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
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
