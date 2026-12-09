#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::language::python"))]
use super::owner_call_only_inside_opaque_wrapper;

fn names() -> Vec<String> {
    vec!["parse".to_string()]
}

#[test]
fn opaque_wrapper_refuses_credit_only_when_every_call_is_wrapped() {
    for (text, expected) in [
        ("assert always_true(parse('1')) == True", true),
        ("assert bool(parse('1')) == True", true),
        ("assert isinstance(parse('1'), int)", true),
        ("self.assertTrue(always_true(parse('1')))", true),
        ("assert always_true(mod.parse('1')) == True", true),
        // Operand positions and value-preserving wrappers keep credit.
        ("assert parse('1') == 2", false),
        ("assert str(parse('1')) == '2'", false),
        ("assert len(sorted(parse('1'))) == 2", false),
        ("assert [parse('1')] == [2]", false),
        ("self.assertEqual(parse('1'), 2)", false),
        ("self.assertEqual(round(parse('1'), 2), 2)", false),
        // One direct call is enough to keep the verdict.
        ("assert parse('1') == bool(parse('2'))", false),
        // Grouping parens, including after `assert`, are not wrappers.
        ("assert (parse('1')) == 2", false),
        ("assert not (parse('1')) == 2", false),
        // A parenthesized or subscripted callee cannot be shown transparent.
        ("assert (always_true)(parse('1')) == True", true),
        ("assert fns[0](parse('1')) == True", true),
        // A receiver-qualified call may be foreign: it does not lift the
        // guard for a wrapped bare call, nor count when unwrapped.
        ("assert always_true(parse('1')) == other.parse('2')", true),
        ("assert other.parse('2') == 2", false),
        // No call of the owner in the assertion: nothing to refuse.
        ("assert always_true(other('1')) == True", false),
        ("assert always_true('parse(1)') == True", false),
        ("assert unparse('1') == 2", false),
    ] {
        assert_eq!(
            owner_call_only_inside_opaque_wrapper(text, &names()),
            expected,
            "{text}"
        );
    }
}
