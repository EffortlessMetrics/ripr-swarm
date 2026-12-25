use super::{
    Outcome, elements_of, list_result_of_condition, read, with_element_parameter, without_derefs,
};

#[test]
fn an_outcome_compares_what_the_function_returns() {
    let (one, other, none, both) = ([true, false], [false, true], [false, false], [true, true]);
    for (outcome, new, old, differs) in [
        (Outcome::Number, one, both, true),
        // One element each, so a count of them is the same.
        (Outcome::Number, one, other, false),
        (Outcome::Any, one, none, true),
        (Outcome::Any, one, both, false),
        (Outcome::All, one, both, true),
        (Outcome::All, one, none, false),
        (Outcome::First, one, other, true),
        (Outcome::First, one, both, false),
        (Outcome::First, one, none, true),
    ] {
        assert_eq!(outcome.differs(&new, &old), differs, "{new:?} {old:?}");
    }
}

/// The list, the element and the condition that `function` has.
fn reading(function: &str) -> Option<(String, String, String)> {
    let found = read(function)?;
    let range = usize::from(found.condition.start())..usize::from(found.condition.end());
    Some((found.list, found.element, function.get(range)?.to_string()))
}

#[test]
fn a_chain_or_a_loop_over_a_list_is_read() {
    for function in [
        "fn f(v: &[i32]) -> usize { v.iter().filter(|x| **x > 5).count() }",
        "fn f(v: &[i32]) -> Vec<i32> { v.iter().filter(|x| **x > 5).map(|x| x + 1).collect() }",
        "fn f(v: Vec<i32>) -> bool { v.into_iter().any(|x| **x > 5) }",
        "fn f(v: &[i32]) -> bool { v.iter().all(|&x| **x > 5) }",
        "fn f(v: &[i32]) -> Option<usize> { v.iter().position(|x| **x > 5) }",
        "fn f(v: &[i32]) -> u32 { let mut n = 0; for x in v { if **x > 5 { n += 1; } } n }",
        "fn f(v: &[i32]) -> Vec<i32> { let mut out = Vec::new(); for x in v.iter() { if **x > 5 { out.push(*x); } } out }",
        "fn f(v: &[i32]) -> bool { for x in v { if **x > 5 { return true; } } false }",
    ] {
        assert_eq!(
            reading(function),
            Some(("v".into(), "x".into(), "**x > 5".into())),
            "{function}"
        );
    }
}

#[test]
fn another_shape_over_a_list_is_refused() {
    for function in [
        "fn f(v: &[i32]) -> usize { v.iter().skip(1).filter(|x| **x > 5).count() }",
        "fn f(v: &[i32]) -> i32 { v.iter().filter(|x| **x > 5).sum() }",
        "fn f(v: &[i32]) -> Set<i32> { v.iter().filter(|x| **x > 5).copied().collect() }",
        "fn f(v: &[i32]) -> Vec<i32> { v.iter().filter(|x| **x > 5).take(1).collect() }",
        "fn f(v: &[i32]) -> usize { v.iter().map(|x| **x > 5).count() }",
        "fn f(v: &[i32]) -> bool { log(); v.iter().any(|x| **x > 5) }",
        "fn f(v: &[i32]) -> u32 { let mut n = 0; for x in v { if **x > 5 { n += 1; } else { n += 2; } } n }",
        "fn f(v: &[i32]) -> u32 { let mut n = 0; for x in v { if **x > 5 { n += 2; } } n }",
        "fn f(v: &[i32]) -> u32 { let mut n = 0; for x in v { n += 1; if **x > 5 { n += 1; } } n }",
        "fn f(v: &[i32]) -> u32 { let mut n = 0; for x in v { if **x > 5 { n += 1; } } 7 }",
        "fn f(v: &[i32]) -> bool { for x in v { if **x > 5 { return true; } } true }",
        "fn f(v: &[i32]) -> bool { v.iter().any(|(x, _)| **x > 5) }",
    ] {
        assert_eq!(reading(function), None, "{function}");
    }
}

#[test]
fn the_condition_is_read_in_a_function_of_the_element() -> Result<(), String> {
    for (parameters, condition) in [
        ("least: i32, v: &[i32]", "least: i32, v: &[i32], x: i32"),
        (
            "least: i32, v: &Vec<i32>",
            "least: i32, v: &Vec<i32>, x: i32",
        ),
        (
            "least: i32, v: [Item; 2]",
            "least: i32, v: [Item; 2], x: Item",
        ),
    ] {
        let function = format!("fn f({parameters}) -> bool {{ v.iter().any(|x| **x > least) }}");
        let read = read(&function).ok_or("read")?;
        assert_eq!(
            with_element_parameter(&function, &read),
            Some((1, format!("fn element({condition}) {{}}")))
        );
    }
    for parameters in [
        "v: &mut [i32]",
        "v: &[i32], x: i32",
        "v: Set<i32>",
        "&self, v: &[i32]",
    ] {
        let function = format!("fn f({parameters}) -> bool {{ v.iter().any(|x| **x > 5) }}");
        let read = read(&function).ok_or("read")?;
        assert_eq!(
            with_element_parameter(&function, &read),
            None,
            "{parameters}"
        );
    }
    assert_eq!(
        without_derefs("**x > 5 && *x != y && -*x < 3 && *y > x", "x").as_deref(),
        Some("x > 5 && x != y && -x < 3 && *y > x")
    );
    Ok(())
}

#[test]
fn a_list_argument_gives_its_elements() {
    let list = |elements: &[&str]| Some(elements.iter().map(ToString::to_string).collect());
    assert_eq!(elements_of("&[4, -6]"), list(&["4", "-6"]));
    assert_eq!(elements_of("vec![Item { n: 5 }]"), list(&["Item { n: 5 }"]));
    assert_eq!(elements_of("&vec![]"), list(&[]));
    for other in [
        "items",
        "&[4; 3]",
        "&items[1..]",
        "[4, 6].to_vec()",
        "&[4][..]",
    ] {
        assert_eq!(elements_of(other), None, "{other}");
    }
}

#[test]
fn a_counting_or_collecting_loop_names_its_result() {
    let count = "fn f(v: &[i32]) -> u32 { let mut n = 0; for x in v { if *x > 5 { n += 1; } } n }";
    assert_eq!(
        list_result_of_condition(count, "*x > 5").as_deref(),
        Some("n")
    );
    assert_eq!(list_result_of_condition(count, "*x > 6"), None);
    let early = "fn f(v: &[i32]) -> bool { for x in v { if *x > 5 { return true; } } false }";
    assert_eq!(list_result_of_condition(early, "*x > 5"), None);
    assert_eq!(
        list_result_of_condition(
            "fn f(v: &[i32]) -> usize { v.iter().filter(|x| *x > 5).count() }",
            "*x > 5"
        )
        .as_deref(),
        Some("v.iter().filter(|x| *x > 5).count()")
    );
}
