#![cfg(any(not(ripr_lib_tests), ripr_lib_test_area = "analysis::classify::owner_pin"))]
use super::*;

fn tail(body: &str) -> Option<AdaptorTail> {
    adaptor_tail_of(body)
}

/// (parameter, position, binding, element derefs, closure body).
fn shape(body: &str) -> Option<(String, usize, String, usize, String)> {
    tail(body).map(|tail| {
        (
            tail.parameter,
            tail.position,
            tail.binding,
            tail.element_derefs,
            tail.closure_body,
        )
    })
}

#[test]
fn admits_each_adaptor_over_a_slice_parameter() {
    let owned = |parameter: &str, position, binding: &str, derefs, body: &str| {
        Some((
            parameter.to_string(),
            position,
            binding.to_string(),
            derefs,
            body.to_string(),
        ))
    };
    assert_eq!(
        shape("pub fn f(xs: &[i32]) -> usize {\n    xs.iter().filter(|&&x| x > 0).count()\n}"),
        owned("xs", 0, "x", 0, "x > 0")
    );
    assert_eq!(
        shape("fn f(xs: &[i32]) -> usize { xs.iter().filter(|x| **x > 0).count() }"),
        owned("xs", 0, "x", 2, "**x > 0")
    );
    assert_eq!(
        shape("fn f(n: u8, days: &[i64]) -> bool { days.iter().any(|&d| d > 30) }"),
        owned("days", 1, "d", 0, "d > 30")
    );
    assert_eq!(
        shape("fn f(xs: Vec<u32>) -> Vec<u32> { xs.iter().map(|x| x * 2).collect::<Vec<_>>() }"),
        owned("xs", 0, "x", 1, "x * 2")
    );
    assert_eq!(
        shape("fn f(xs: &Vec<u64>) -> u64 { xs.iter().map(|&p| p * 100).sum() }"),
        owned("xs", 0, "p", 0, "p * 100")
    );
    assert_eq!(
        shape("fn f(xs: &'a mut [u8]) -> bool { xs.iter().all(|&b| b < MAX) }"),
        owned("xs", 0, "b", 0, "b < MAX")
    );
    let filter = tail("fn f(xs: &[i32]) -> usize { xs.iter().filter(|x| **x > 0).count() }");
    assert_eq!(
        filter
            .as_ref()
            .map(|tail| ["x", "*x", "**x", "***x", "y"].map(|operand| tail.reads_element(operand))),
        Some([true, true, true, false, false])
    );
    assert_eq!(
        filter.as_ref().map(|tail| (
            tail.tail_is("xs.iter().filter(|x|\n  **x > 0).count();"),
            tail.tail_is("xs.iter().filter(|x| **x > 1).count()"),
            tail.closure_body_is("**x  > 0"),
            tail.closure_body_is("x > 0"),
        )),
        Some((true, false, true, false))
    );
}

#[test]
fn refuses_shapes_outside_the_spec() {
    for body in [
        // Not one of the listed adaptors.
        "fn f(xs: &[i32]) -> Option<&i32> { xs.iter().find(|&&x| x > 0) }",
        "fn f(xs: &[i32]) -> i32 { xs.iter().fold(0, |a, &x| a + x) }",
        "fn f(xs: &[i32]) -> usize { xs.iter().take_while(|x| **x > 0).count() }",
        "fn f(xs: &[i32]) -> Option<usize> { xs.iter().position(|&x| x > 0) }",
        // A nested closure, `&&`, `||`, a branch or a macro in the body.
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| [1].iter().any(|&y| y == x)).count() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| x > 0 && x < 9).count() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| x > 0 || x < -9).count() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| if x > 0 { true } else { false }).count() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| matches!(x, 1)).count() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| { x > 0 }).count() }",
        // A captured local or parameter.
        "fn f(xs: &[i32], limit: i32) -> usize { xs.iter().filter(|&&x| x > limit).count() }",
        // A receiver other than a slice parameter, or a statement before.
        "fn f(xs: &[i32]) -> usize { xs.to_vec().iter().filter(|&&x| x > 0).count() }",
        "fn f(xs: &Coll) -> usize { xs.iter().filter(|&&x| x > 0).count() }",
        "fn f(xs: &[i32]) -> usize { let xs = &xs[1..]; xs.iter().filter(|&&x| x > 0).count() }",
        "fn f(xs: impl Iterator<Item = i32>) -> usize { xs.filter(|&x| x > 0).count() }",
        // A destructuring, typed or `mut` pattern, a `move` closure.
        "fn f(xs: &[(i32, i32)]) -> usize { xs.iter().filter(|&&(a, _)| a > 0).count() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|x: &&i32| **x > 0).count() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(move |&&x| x > 0).count() }",
        // More `&` than the adaptor hands.
        "fn f(xs: &[i32]) -> bool { xs.iter().any(|&&x| x > 0) }",
        // A terminal with arguments, or another terminal.
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| x > 0).count(1) }",
        "fn f(xs: &[i32]) -> Vec<i32> { xs.iter().map(|&x| x * 2).collect(v) }",
        "fn f(xs: &[i32]) -> Option<i32> { xs.iter().map(|&x| x * 2).max() }",
        // Not the slice's own `iter`.
        "fn f(xs: Vec<i32>) -> usize { xs.into_iter().filter(|&x| x > 0).count() }",
        "fn f(xs: Vec<i32>) -> usize { xs.iter_mut().filter(|x| **x > 0).count() }",
    ] {
        assert_eq!(tail(body), None, "{body}");
    }
}

/// Only adaptor/terminal pairs that keep every closure value in the
/// owner's result are admitted.
#[test]
fn admits_only_consumers_that_keep_every_closure_value() {
    for body in [
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| x > 0).count() }",
        "fn f(xs: &[i32]) -> Vec<&i32> { xs.iter().filter(|&&x| x > 0).collect() }",
        "fn f(xs: &[i32]) -> Vec<bool> { xs.iter().map(|&x| x > 0).collect() }",
        "fn f(xs: &[i32]) -> Vec<i32> { xs.iter().map(|&x| x * 2).collect::<Vec<i32>>() }",
        "fn f(xs: &[i32]) -> i32 { xs.iter().map(|&x| x * 2 + 1).sum() }",
        "fn f(xs: &[i32]) -> i64 { xs.iter().map(|&x| x - 3).sum::<i64>() }",
        "fn f(xs: &[i32]) -> bool { xs.iter().any(|&x| x > 0) }",
        "fn f(xs: &[i32]) -> bool { xs.iter().all(|&x| x > 0) }",
    ] {
        assert!(tail(body).is_some(), "{body}");
    }
    for body in [
        // `map` + `count` ignores the closure value.
        "fn f(xs: &[i32]) -> usize { xs.iter().map(|&x| x > 0).count() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().map(|&x| x * 2).count() }",
        // A set loses order and multiplicity, by turbofish or return type.
        "fn f(xs: &[i32]) -> HashSet<bool> { xs.iter().map(|&x| x > 0).collect() }",
        "fn f(xs: &[i32]) -> BTreeSet<bool> { xs.iter().map(|&x| x > 0).collect() }",
        "fn f(xs: &[i32]) -> usize { xs.iter().map(|&x| x > 0).collect::<HashSet<_>>() }",
        "fn f(xs: &[i32]) -> HashSet<&i32> { xs.iter().filter(|&&x| x > 0).collect() }",
        "fn f(xs: &[i32]) -> std::collections::BTreeSet<&i32> { xs.iter().filter(|&&x| x > 0).collect() }",
        // A collect target ripr cannot see, or an alias.
        "fn f(xs: &[i32]) -> impl Sized { xs.iter().map(|&x| x > 0).collect::<_>() }",
        "fn f(xs: &[i32]) -> Bools { xs.iter().map(|&x| x > 0).collect() }",
        // `filter` + `sum`: a kept or dropped additive identity sums alike.
        "fn f(xs: &[i32]) -> i32 { xs.iter().filter(|&&x| x > 0).sum() }",
        "fn f(xs: &[i32]) -> i32 { xs.iter().filter(|&&x| x >= 0).sum::<i32>() }",
        // `map` + `sum` over a comparison, a negation or a cast.
        "fn f(xs: &[i32]) -> u32 { xs.iter().map(|&x| (x > 0) as u32).sum() }",
        "fn f(xs: &[i32]) -> u32 { xs.iter().map(|&x| x as u32).sum() }",
        "fn f(xs: &[i32]) -> i32 { xs.iter().map(|&x| x == 0).sum() }",
        // A lazy iterator, or a terminal after `any` / `all`.
        "fn f(xs: &[i32]) -> impl Iterator { xs.iter().filter(|&&x| x > 0) }",
        "fn f(xs: &[i32]) -> impl Iterator { xs.iter().map(|&x| x * 2) }",
        "fn f(xs: &[i32]) -> usize { xs.iter().any(|&x| x > 0).count() }",
        // `filter` + `count` with a turbofish is not the plain terminal.
        "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| x > 0).count::<usize>() }",
    ] {
        assert_eq!(tail(body), None, "{body}");
    }
}

#[test]
fn short_circuit_runs_reach_the_boundary_only_when_it_decides() {
    let reaches = |body: &str, run: &[&str], boundary: &str| {
        let run = run
            .iter()
            .map(|element| element.to_string())
            .collect::<Vec<_>>();
        tail(body).map(|tail| tail.run_reaches_boundary(&run, boundary))
    };
    let filter = "fn f(xs: &[i32]) -> usize { xs.iter().filter(|&&x| x > 0).count() }";
    assert_eq!(reaches(filter, &["5", "0"], "0"), Some(true));
    assert_eq!(reaches(filter, &["5", "1_0"], "10"), Some(true));
    assert_eq!(reaches(filter, &["5", "7"], "0"), Some(false));
    let any = "fn f(xs: &[i32]) -> bool { xs.iter().any(|&d| d > 30) }";
    assert_eq!(reaches(any, &["30", "2"], "30"), Some(true));
    assert_eq!(reaches(any, &["31", "30"], "30"), Some(false));
    assert_eq!(reaches(any, &["30", "31"], "30"), Some(false));
    // The binding on the right: `30 < d` is false for 2.
    let reversed = "fn f(xs: &[i32]) -> bool { xs.iter().any(|&d| 30 < d) }";
    assert_eq!(reaches(reversed, &["2", "30"], "30"), Some(true));
    let all = "fn f(xs: &[i32]) -> bool { xs.iter().all(|&d| d >= 30) }";
    assert_eq!(reaches(all, &["40", "30"], "30"), Some(true));
    assert_eq!(reaches(all, &["2", "30"], "30"), Some(false));
    // An element the comparison cannot evaluate counts as deciding.
    assert_eq!(reaches(any, &["30", "2.5"], "30"), Some(false));
    let float = "fn f(xs: &[f64]) -> bool { xs.iter().any(|&d| d > 1.5) }";
    assert_eq!(reaches(float, &["1.5", "0.5"], "1.5"), Some(true));
}

fn test_body(start_line: usize, body: &str) -> TestSummary {
    TestSummary {
        name: "checks".to_string(),
        file: std::path::PathBuf::from("src/lib.rs"),
        start_line,
        end_line: start_line + body.lines().count(),
        body: body.to_string().into(),
        calls: crate::analysis::facts::SharedFactSlice::empty(),
        assertions: Vec::new(),
        literals: crate::analysis::facts::SharedFactSlice::empty(),
        attrs: crate::analysis::facts::SharedFactSlice::empty(),
        nested_fn_names: crate::analysis::facts::SharedFactSlice::empty(),
        let_bindings: crate::analysis::facts::SharedFactSlice::empty(),
        generated: None,
    }
}

#[test]
fn table_column_is_read_only_for_a_call_inside_its_loop() {
    // #8012: the call after the loop names the module `const x`, not the
    // loop's rows, so the closure is not credited as run.
    let off_loop = test_body(
        10,
        "fn t() {\n    for (x, want) in [(&[2], 6)] { let _ = (x, want); }\n    assert_eq!(f(x), 0);\n}",
    );
    assert!(!pinned_call_runs_closure(&off_loop, None, "f(x)", "f", 0));
    let in_loop = test_body(
        10,
        "fn t() {\n    for (x, want) in [(&[1], 6)] {\n        assert_eq!(f(x), want);\n    }\n}",
    );
    assert!(pinned_call_runs_closure(&in_loop, None, "f(x)", "f", 0));
    // A call text that occurs twice cannot be told apart by position, so
    // it is not read from the table either (old code credited it).
    let twice = test_body(
        10,
        "fn t() {\n    for (x, want) in [(&[1], 6)] {\n        assert_eq!(f(x), want);\n        assert_eq!(f(x), want);\n    }\n}",
    );
    assert!(!pinned_call_runs_closure(&twice, None, "f(x)", "f", 0));
}

/// Rule 2 reads a borrowed helper assertion's argument at each of the
/// test's eager helper calls.
#[test]
fn helper_parameter_runs_are_read_at_each_helper_call() {
    let test = test_body(
        10,
        "fn checks() {\n    check(&[31], true);\n    check(&[], false);\n    let v = [3];\n    check(&v, true);\n    check(&[30], false); check(&v, true);\n}",
    );
    let loan = |call_lines: Vec<usize>| HelperLoan {
        name: "check".to_string(),
        helper: "fn check(days: &[i64], want: bool) { assert_eq!(any_overdue(days), want); }"
            .to_string(),
        parameters: vec!["days".to_string(), "want".to_string()],
        call_lines,
        eager_call_lines: Vec::new(),
    };
    let runs = |call_lines: Vec<usize>, argument: &str| {
        argument_sequences(
            &test,
            Some(&loan(call_lines)),
            argument,
            "any_overdue(days)",
        )
    };
    assert_eq!(
        runs(vec![11, 12], "days"),
        Some(vec![vec!["31".to_string()], Vec::new()])
    );
    // The `&v` call is unreadable, so every run is.
    assert_eq!(runs(vec![11, 12, 14], "days"), None);
    // No eager call, or a name that is not the helper's parameter.
    assert_eq!(runs(Vec::new(), "days"), None);
    assert_eq!(runs(vec![11], "other"), None);
    let pinned = |call_lines: Vec<usize>| {
        pinned_call_runs_closure(
            &test,
            Some(&loan(call_lines)),
            "any_overdue(days)",
            "any_overdue",
            0,
        )
    };
    // Two helper calls on line 15: the `&v` one must not read `[30]`.
    assert_eq!(runs(vec![11, 15], "days"), None);
    assert!(!pinned(vec![11, 15]));
    assert!(pinned(vec![11, 12]));
    assert!(!pinned(vec![12]));
    assert!(!pinned(vec![11, 14]));
}

#[test]
fn call_count_counts_every_call_form_of_the_name() {
    assert_eq!(call_count("assert_eq!(score(&[0]), 1);", "score"), 1);
    assert_eq!(
        call_count("assert_eq!(score(&[0]), score(&v));", "score"),
        2
    );
    // A turbofish or macro call next to a plain call still makes two.
    assert_eq!(
        call_count("assert_eq!(score(&[0]), score::<i32>(&v));", "score"),
        2
    );
    assert_eq!(
        call_count("assert_eq!(score(&[0]), score!(v));", "score"),
        2
    );
    // Comments, strings and longer names are not calls.
    assert_eq!(call_count("score(&[0]); // score(&v)", "score"), 1);
    assert_eq!(
        call_count("score(&[0]); \"score(&v)\"; scores(&v);", "score"),
        1
    );
}

#[test]
fn literal_sequences_read_only_literal_elements() {
    assert_eq!(
        literal_sequence("&[-1, 0, 3, 7]"),
        Some(vec!["-1".into(), "0".into(), "3".into(), "7".into()])
    );
    assert_eq!(literal_sequence("[31]"), Some(vec!["31".into()]));
    assert_eq!(
        literal_sequence("vec![1.5, 2]"),
        Some(vec!["1.5".into(), "2".into()])
    );
    assert_eq!(
        literal_sequence("&vec![true, 'a']"),
        Some(vec!["true".into(), "'a'".into()])
    );
    // #9490: a plain string element is a run element, commas included.
    assert_eq!(
        literal_sequence("&[\"1\", \"a, b\"]"),
        Some(vec!["\"1\"".into(), "\"a, b\"".into()])
    );
    assert_eq!(literal_sequence("&[]"), Some(Vec::new()));
    assert_eq!(literal_sequence("vec![]"), Some(Vec::new()));
    for unreadable in [
        "&v",
        "&ages",
        "vec![40; n]",
        "&[0; 4]",
        "&[1, n]",
        "&[1 + 1]",
        "&[3u32]",
        "&[f(1)]",
        "&[\"a\\n\"]",
        "&[\"a\", b]",
        "&[\"a]",
        "&[\"a\"b\"]",
        "0..4",
        "&[1, 2][..]",
        "&[.5]",
        "&[_1]",
        "&[0x10, 20]",
        "&[1e3]",
        "&[0b1]",
        "&[1_]",
    ] {
        assert_eq!(literal_sequence(unreadable), None, "{unreadable}");
    }
}
