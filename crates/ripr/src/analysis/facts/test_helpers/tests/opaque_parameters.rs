//! #9478: a helper that calls a parameter the test fills with a function value
//! (bitflags' `case(value, &rows, TestFlags::contains)`) still lends its own
//! calls and the assertions that call only functions it names.

use super::*;

const FLAGS: &str = "pub trait Flags: Sized + Copy {\n    fn bits(&self) -> u32;\n\n    fn contains(&self, other: Self) -> bool {\n        self.bits() & other.bits() == other.bits()\n    }\n}\n\n#[derive(Clone, Copy, Debug)]\npub struct F(pub u32);\n\nimpl Flags for F {\n    fn bits(&self) -> u32 {\n        self.0\n    }\n}\n\n";

fn flags_source(test_body: &str, helper: &str) -> String {
    format!(
        "{FLAGS}#[cfg(test)]\nmod tests {{\n    use super::*;\n\n    #[test]\n    fn cases() {{\n{test_body}    }}\n\n{helper}}}\n"
    )
}

/// The bitflags `src/tests/contains.rs` helper, reduced: a `mut` callable
/// parameter called inside a loop beside a trait-path call of the owner.
const BITFLAGS_CASE: &str = "    fn case<T: Flags + std::fmt::Debug + Copy>(\n        value: T,\n        inputs: &[(T, bool)],\n        mut inherent: impl FnMut(&T, T) -> bool,\n    ) {\n        for (input, expected) in inputs {\n            assert_eq!(*expected, inherent(&value, *input), \"{:?}.contains({:?})\", value, input);\n            assert_eq!(*expected, Flags::contains(&value, *input), \"Flags::contains({:?}, {:?})\", value, input);\n        }\n    }\n";

#[test]
fn function_value_parameter_lends_the_helpers_own_owner_call_and_its_assertion()
-> Result<(), Box<dyn Error>> {
    let index = index_for(&flags_source(
        "        case(F(3), &[(F(1), true), (F(4), false)], F::contains);\n",
        BITFLAGS_CASE,
    ))?;
    let test = test_named(&index, "cases")?;
    assert!(calls(test).contains(&"contains"), "{:?}", calls(test));
    assert!(!calls(test).contains(&"inherent"), "{:?}", calls(test));
    assert_eq!(
        assertion_texts(test),
        vec![
            "assert_eq!(*expected, Flags::contains(&value, *input), \"Flags::contains({:?}, {:?})\", value, input);"
        ]
    );
    Ok(())
}

#[test]
fn call_making_closure_keeps_the_opaque_route_closed() -> Result<(), Box<dyn Error>> {
    // The closure's own call sits in the test body; an assertion after an
    // invocation this route cannot order must not be credited to it.
    let index = index_for(&flags_source(
        "        case(F(3), &[(F(1), true)], |v, i| Flags::contains(v, i));\n",
        BITFLAGS_CASE,
    ))?;
    let test = test_named(&index, "cases")?;
    assert!(test.assertions.is_empty(), "{:?}", assertion_texts(test));
    Ok(())
}

#[test]
fn assertion_on_a_parameter_result_is_not_lent() -> Result<(), Box<dyn Error>> {
    // `got` is whatever the function value returned; the assertion calls no
    // function the helper names, so the helper lends nothing.
    let helper = "    fn run(value: F, f: impl Fn(F) -> bool, want: bool) {\n        let got = f(value);\n        assert_eq!(got, want);\n    }\n";
    let index = index_for(&format!(
        "{}fn probe(v: F) -> bool {{ v.contains(F(1)) }}\n",
        flags_source("        run(F(3), probe, true);\n", helper)
    ))?;
    let test = test_named(&index, "cases")?;
    assert!(test.assertions.is_empty(), "{:?}", assertion_texts(test));
    assert!(!calls(test).contains(&"f"), "{:?}", calls(test));
    Ok(())
}

#[test]
fn called_local_binding_that_is_not_a_parameter_keeps_the_helper_closed()
-> Result<(), Box<dyn Error>> {
    // A `let` bound and called in the helper is not a parameter: the test
    // never chose what it runs, so this route does not open.
    let helper = "    fn run(value: F, want: bool) {\n        let check = Flags::contains;\n        assert_eq!(check(&value, F(1)), want);\n        assert_eq!(Flags::contains(&value, F(1)), want);\n    }\n";
    let index = index_for(&flags_source("        run(F(3), true);\n", helper))?;
    let test = test_named(&index, "cases")?;
    assert!(test.assertions.is_empty(), "{:?}", assertion_texts(test));
    Ok(())
}

#[test]
fn opaque_callable_param_names_admit_mut_and_refuse_rebound_or_ref_patterns() {
    let names = |text: &str| {
        crate::analysis::syntax::opaque_callable_param_names(text)
            .map(|names| names.into_iter().collect::<Vec<_>>())
    };
    assert_eq!(
        names("fn h(a: u32, mut f: impl FnMut()) { f(); }"),
        Some(vec!["a".to_string(), "f".to_string()])
    );
    // Rebound inside the body: the name no longer only means the argument.
    assert_eq!(names("fn h(f: fn()) { let f = g; f(); }"), Some(Vec::new()));
    assert_eq!(
        names("fn h(ref f: fn(), (a, b): (u8, u8)) {}"),
        Some(Vec::new())
    );
    assert_eq!(names("fn h(&self, f: fn()) { f(); }"), None);
}

#[test]
fn assertion_comparing_a_parameter_fed_binding_with_the_owner_is_not_lent()
-> Result<(), Box<dyn Error>> {
    // Review of #18633: with `f` the owner, `got` is `owner(v)` and the
    // assertion compares the owner with itself.
    let helper = "    fn run(value: F, input: F, f: impl Fn(&F, F) -> bool) {\n        let got = f(&value, input);\n        let seen = !got;\n        assert_eq!(!seen, Flags::contains(&value, input));\n    }\n";
    let index = index_for(&flags_source(
        "        run(F(3), F(1), F::contains);\n",
        helper,
    ))?;
    let test = test_named(&index, "cases")?;
    assert!(test.assertions.is_empty(), "{:?}", assertion_texts(test));
    Ok(())
}

#[test]
fn assertion_reading_a_mutably_borrowed_argument_is_not_lent() -> Result<(), Box<dyn Error>> {
    let helper = "    fn run(value: F, input: F, f: impl Fn(&mut bool, &F, F)) {\n        let mut got = false;\n        f(&mut got, &value, input);\n        assert_eq!(got, Flags::contains(&value, input));\n    }\n";
    let index = index_for(&flags_source("        run(F(3), F(1), fill);\n", helper))?;
    let test = test_named(&index, "cases")?;
    assert!(test.assertions.is_empty(), "{:?}", assertion_texts(test));
    Ok(())
}

#[test]
fn lendable_names_admit_immutable_uncalled_parameters_and_for_bindings_over_them() {
    let readable = |text: &str| {
        crate::analysis::syntax::lendable_names(text, &["f".to_string()])
            .map(|names| names.readable.into_iter().collect::<Vec<_>>())
    };
    assert_eq!(
        readable(
            "fn h(v: u8, rows: &[(u8, bool)], f: impl Fn(u8) -> bool) { for (i, e) in rows { let x = 1; } }"
        ),
        Some(vec![
            "e".to_string(),
            "i".to_string(),
            "rows".to_string(),
            "v".to_string()
        ])
    );
    // `mut`, a `&mut` type, a rebinding and a loop over a local all stay out.
    assert_eq!(
        readable(
            "fn h(mut a: u8, b: &mut Vec<u8>, c: u8, f: fn()) { let c = 2; let s = vec![1]; for x in s {} }"
        ),
        Some(Vec::new())
    );
    assert_eq!(readable("fn h(&self, v: u8) {}"), None);
}

#[test]
fn a_value_stored_in_a_helper_local_is_never_lent() -> Result<(), Box<dyn Error>> {
    // Second and third reviews of #18633: every store of the opaque value in a
    // local the assertion then compares with the owner. Only immutable,
    // uncalled parameters (and `for` bindings over them) are readable.
    let cases = [
        "let mut s = Vec::new();\n        s.push(f(&value, input));\n        assert_eq!(s[0], Flags::contains(&value, input));",
        "let mut s = std::collections::BTreeMap::new();\n        s.insert(0, f(&value, input));\n        assert_eq!(s[&0], Flags::contains(&value, input));",
        "let s = std::cell::Cell::new(false);\n        s.set(f(&value, input));\n        assert_eq!(s.get(), Flags::contains(&value, input));",
        "let mut s = Vec::new();\n        s.extend([f(&value, input)]);\n        assert_eq!(s[0], Flags::contains(&value, input));",
        "let mut s = Vec::new();\n        let r = &mut s;\n        r.push(f(&value, input));\n        assert_eq!(s[0], Flags::contains(&value, input));",
        "let mut s = vec![false];\n        let slot = &mut s[0];\n        *slot = f(&value, input);\n        assert_eq!(s[0], Flags::contains(&value, input));",
        "let mut s = vec![false];\n        for slot in s.iter_mut() {\n            *slot = f(&value, input);\n        }\n        assert_eq!(s[0], Flags::contains(&value, input));",
        "let mut s = Vec::new();\n        assert!({ s.push(f(&value, input)); true });\n        assert_eq!(s[0], Flags::contains(&value, input));",
        "let mut s = Vec::new();\n        dbg!(s.push(f(&value, input)));\n        assert_eq!(s[0], Flags::contains(&value, input));",
        "let mut s = Vec::new();\n        let _ = vec![{ s.push(f(&value, input)); 0 }];\n        assert_eq!(s[0], Flags::contains(&value, input));",
    ];
    for body in cases {
        let helper = format!(
            "    fn run(value: F, input: F, f: impl Fn(&F, F) -> bool) {{\n        {body}\n    }}\n"
        );
        let index = index_for(&flags_source(
            "        run(F(3), F(1), F::contains);\n",
            &helper,
        ))?;
        let test = test_named(&index, "cases")?;
        assert!(
            test.assertions.is_empty(),
            "{body}: {:?}",
            assertion_texts(test)
        );
    }
    Ok(())
}
