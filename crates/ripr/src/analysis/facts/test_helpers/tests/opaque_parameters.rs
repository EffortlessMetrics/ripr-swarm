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
    let helper = "    fn run(value: &F, want: bool) {\n        let check = Flags::contains;\n        assert_eq!(check(value, F(1)), want);\n        assert_eq!(Flags::contains(value, F(1)), want);\n    }\n";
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
    let helper = "    fn run<T: Flags>(value: T, input: T, f: impl Fn(&T, T) -> bool) {\n        let got = f(&value, input);\n        let seen = !got;\n        assert_eq!(!seen, Flags::contains(&value, input));\n    }\n";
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
    let helper = "    fn run<T: Flags>(value: T, input: T, f: impl Fn(&mut bool, &T, T)) {\n        let mut got = false;\n        f(&mut got, &value, input);\n        assert_eq!(got, Flags::contains(&value, input));\n    }\n";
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
    // A path by value may name `&mut` (an alias, or a struct holding one); only
    // primitives, `String` and the function's type parameters are read-only by
    // value, and any path is behind a shared reference.
    assert_eq!(
        readable(
            "fn h<T>(t: T, s: Slot<'_>, k: Hold<'_>, w: F, p: &Slot<'_>, q: &[(T, String)], r: &Vec<&mut u8>, f: fn()) {}"
        ),
        Some(vec!["p".to_string(), "q".to_string(), "t".to_string()])
    );
    assert_eq!(
        readable("fn h(cell: &std::cell::Cell<bool>, f: fn()) {}"),
        Some(Vec::new())
    );
    assert!(
        !readable("fn h(cell: &std::cell::Cell<bool>, value: u8, f: fn()) { let _ = cell; }")
            .is_some_and(|names| names.contains(&"cell".to_string()))
    );
    assert_eq!(
        readable("fn h(pair: &(std::cell::Cell<bool>, u32), f: fn()) {}"),
        Some(Vec::new())
    );
}

#[test]
fn a_parameter_written_through_its_type_is_never_read() -> Result<(), Box<dyn Error>> {
    // Second review of #18633 (comment 7579055274): `Slot` hides `&mut bool`,
    // so `*slot = f(..)` stores the function value's result through an
    // immutable binding and the assertion compared the owner with itself.
    let items = "    type Slot<'a> = &'a mut bool;\n\n    struct Hold<'a> {\n        r: &'a mut bool,\n    }\n\n";
    let rows = [
        (
            "slot: Slot<'_>, value: T, input: T, f: impl Fn(&T, T) -> bool",
            "*slot = f(&value, input);",
            "assert_eq!(*slot, Flags::contains(&value, input));",
        ),
        (
            "hold: Hold<'_>, value: T, input: T, f: impl Fn(&T, T) -> bool",
            "*hold.r = f(&value, input);",
            "assert_eq!(*hold.r, Flags::contains(&value, input));",
        ),
        (
            "slot: Slot<'_>, value: T, input: T, f: fn(Slot<'_>, &T, T)",
            "f(&mut *slot, &value, input);",
            "assert_eq!(*slot, Flags::contains(&value, input));",
        ),
    ];
    for (parameters, store, read) in rows {
        // Control: the same helper still lends an assertion that reads only
        // the read-only parameters, so the refusal below is the slot's.
        let control = "assert!(Flags::contains(&value, input));";
        let helper = format!(
            "{items}    fn run<T: Flags>({parameters}) {{\n        {store}\n        {read}\n        {control}\n    }}\n"
        );
        let index = index_for(&flags_source(
            "        let mut b = false;\n        run(&mut b, F(3), F(1), F::contains);\n",
            &helper,
        ))?;
        let test = test_named(&index, "cases")?;
        assert_eq!(assertion_texts(test), vec![control], "{parameters}");
    }
    Ok(())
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
            "    fn run<T: Flags>(value: T, input: T, f: impl Fn(&T, T) -> bool) {{\n        {body}\n    }}\n"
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

#[test]
fn assertion_reading_a_shared_cell_parameter_is_not_lent() -> Result<(), Box<dyn Error>> {
    let helper = "    fn fill_cell<T: Flags>(cell: &std::cell::Cell<bool>, value: &T, input: T) {\n        cell.set(Flags::contains(value, input));\n    }\n\n    fn run<T: Flags>(cell: &std::cell::Cell<bool>, value: T, input: T, f: impl Fn(&std::cell::Cell<bool>, &T, T)) {\n        f(cell, &value, input);\n        assert_eq!(cell.get(), Flags::contains(&value, input));\n    }\n";
    let index = index_for(&flags_source(
        "        let cell = std::cell::Cell::new(false);\n        run(&cell, F(3), F(1), fill_cell);\n",
        helper,
    ))?;
    let test = test_named(&index, "cases")?;
    assert!(test.assertions.is_empty(), "{:?}", assertion_texts(test));
    Ok(())
}

#[test]
fn assertion_reading_a_module_static_store_is_not_lent() -> Result<(), Box<dyn Error>> {
    let helper = "    static STORE: std::sync::Mutex<bool> = std::sync::Mutex::new(false);\n\n    fn store<T: Flags>(value: &T, input: T) {\n        *STORE.lock().unwrap() = Flags::contains(value, input);\n    }\n\n    fn run<T: Flags>(value: T, input: T, f: impl Fn(&T, T)) {\n        f(&value, input);\n        assert_eq!(*STORE.lock().unwrap(), Flags::contains(&value, input));\n    }\n";
    let index = index_for(&flags_source("        run(F(3), F(1), store);\n", helper))?;
    let test = test_named(&index, "cases")?;
    assert!(test.assertions.is_empty(), "{:?}", assertion_texts(test));
    Ok(())
}

#[test]
fn shared_reference_to_nested_interior_mutability_is_not_lent() -> Result<(), Box<dyn Error>> {
    let helper = "    fn fill_arc<T: Flags>(slot: &std::sync::Arc<std::sync::Mutex<bool>>, value: &T, input: T) {\n        *slot.lock().unwrap() = Flags::contains(value, input);\n    }\n\n    fn run<T: Flags>(slot: &std::sync::Arc<std::sync::Mutex<bool>>, value: T, input: T, f: impl Fn(&std::sync::Arc<std::sync::Mutex<bool>>, &T, T)) {\n        f(slot, &value, input);\n        assert_eq!(*slot.lock().unwrap(), Flags::contains(&value, input));\n    }\n";
    let index = index_for(&flags_source(
        "        let slot = std::sync::Arc::new(std::sync::Mutex::new(false));\n        run(&slot, F(3), F(1), fill_arc);\n",
        helper,
    ))?;
    let test = test_named(&index, "cases")?;
    assert!(test.assertions.is_empty(), "{:?}", assertion_texts(test));
    Ok(())
}

#[test]
fn module_const_positive_control_still_lends() -> Result<(), Box<dyn Error>> {
    let helper = "    const LIMIT: u32 = 4;\n\n    fn run<T: Flags>(value: T, input: T, f: impl Fn(&T, T)) {\n        f(&value, input);\n        assert!(Flags::contains(&value, input));\n        assert_eq!(LIMIT, value.bits());\n    }\n";
    let index = index_for(&flags_source(
        "        run(F(3), F(1), F::contains);\n",
        helper,
    ))?;
    let test = test_named(&index, "cases")?;
    assert_eq!(
        assertion_texts(test),
        vec![
            "assert!(Flags::contains(&value, input));",
            "assert_eq!(LIMIT, value.bits());"
        ]
    );
    Ok(())
}

#[test]
fn the_file_is_parsed_for_its_statics_once_however_many_tests_ask() -> Result<(), Box<dyn Error>> {
    // The fold's own parses for a file where `extra` further tests hand the
    // helper a function value, each lent the assertion only the statics allow.
    let fold_parses = |extra: usize| -> Result<usize, Box<dyn Error>> {
        let call = "case(F(3), &[(F(1), true), (F(4), false)], F::contains);";
        let more: String = (0..extra)
            .map(|n| format!("    #[test]\n    fn more_{n}() {{\n        {call}\n    }}\n\n"))
            .collect();
        let mut index = index_for(&flags_source(
            &format!("        {call}\n"),
            &format!("{more}{BITFLAGS_CASE}"),
        ))?;
        credit_same_file_assertion_helpers(&mut index);
        let parses = last_fold_parses();
        assert_eq!(index.tests().len(), extra + 1, "premise: every test");
        for test in index.tests() {
            assert_eq!(assertion_texts(test).len(), 1, "premise: {}", test.name);
        }
        Ok(parses)
    };
    let (one, two, four) = (fold_parses(0)?, fold_parses(1)?, fold_parses(3)?);
    // A further test costs a parse of its own body, never one more of the file
    // or of the helper, whose callable and lendable names are kept (#8629).
    assert_eq!(two - one, 1);
    assert_eq!(four - one, 3);
    Ok(())
}
