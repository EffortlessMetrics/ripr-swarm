#![cfg(not(ripr_lib_test_skip = "analysis::extract"))]
use super::*;

#[test]
fn parses_map_collect_chain() {
    let line = "assert_eq!(vec![1, 2].into_iter().map(inc).collect::<Vec<_>>(), vec![2, 3]);";
    let calls = synthetic_calls_in_line(line);
    assert_eq!(calls, vec![("inc".to_string(), "inc(1)".to_string(), true)]);
}

fn reach_names(body: &str) -> Vec<String> {
    let mut calls = Vec::new();
    add_path_value_map_calls(body, body, 1, &mut calls);
    calls.into_iter().map(|call| call.name).collect()
}

#[test]
fn a_bare_name_the_body_binds_locally_adds_no_owner_call() {
    let chain = "assert_eq!(vec![1, 2].into_iter().map(inc).collect::<Vec<_>>(), vec![1, 2]);";
    let unbound = format!("fn t() {{\n    {chain}\n}}\n");
    assert_eq!(reach_names(&unbound), vec!["inc".to_string()]);
    let closure = format!("fn t() {{\n    let inc = |x| x;\n    {chain}\n}}\n");
    assert!(reach_names(&closure).is_empty());
    let nested = format!("fn t() {{\n    fn inc(x: i32) -> i32 {{ x }}\n    {chain}\n}}\n");
    assert!(reach_names(&nested).is_empty());
}

#[test]
fn a_named_import_withholds_only_the_matching_bare_owner_call() {
    let chain = "assert_eq!(vec![1, 2].into_iter().map(inc).collect::<Vec<_>>(), vec![2, 3]);";
    let harmless = format!("fn t() {{\n    use super::alternate::other;\n    {chain}\n}}\n");
    assert_eq!(reach_names(&harmless), vec!["inc".to_string()]);

    let rebound = format!("fn t() {{\n    use super::alternate::inc;\n    {chain}\n}}\n");
    assert!(reach_names(&rebound).is_empty());

    // Even a named import of the owner itself binds the bare spelling.
    let owner = format!("fn t() {{\n    use super::inc;\n    {chain}\n}}\n");
    assert!(reach_names(&owner).is_empty());
}

#[test]
fn a_claimed_trial_span_withholds_a_bare_call_without_a_complete_function() {
    // harness_registry passes the span from the trial path to its closing `)`.
    let span = r#"libtest_mimic::Trial::test("mapped", || {
        let _values = [1, 2].into_iter().map(inc).collect::<Vec<_>>();
        Ok(())
    })"#;
    assert!(reach_names(span).is_empty());

    let function = format!("fn register() {{\n    vec![{span}];\n}}\n");
    assert_eq!(reach_names(&function), vec!["inc".to_string()]);
}

#[test]
fn a_glob_import_in_the_body_keeps_the_owner_call() {
    let body = "fn t() {\n    use super::*;\n    assert_eq!(vec![1, 2].into_iter().map(inc).collect::<Vec<_>>(), vec![2, 3]);\n}\n";
    assert_eq!(reach_names(body), vec!["inc".to_string()]);
}

#[test]
fn a_path_owner_keeps_its_call_when_a_same_leaf_local_exists() {
    let body = "fn t() {\n    let inc = |x| x;\n    assert_eq!(vec![1, 2].into_iter().map(m::inc).collect::<Vec<_>>(), vec![2, 3]);\n}\n";
    assert_eq!(reach_names(body), vec!["inc".to_string()]);
}

#[test]
fn a_trailing_comma_is_not_an_element_but_a_wrapped_literal_is_refused() {
    assert_eq!(
        literal_sequence("vec![1, 2,]"),
        Some(vec!["1".to_string(), "2".to_string()])
    );
    assert_eq!(literal_sequence("wrap(vec![1, 2])"), None);
    assert_eq!(literal_sequence("vec![1, 2].len()"), None);
    assert_eq!(
        literal_sequence("[1, 2] "),
        Some(vec!["1".to_string(), "2".to_string()])
    );
}

#[test]
fn integer_elements_are_whole_decimal_literals_only() {
    assert_eq!(integer_element("1_000"), Some(1000));
    assert_eq!(integer_element("-7"), Some(-7));
    assert_eq!(integer_element("1u32"), Some(1));
    for unread in [
        "0x10", "1e3", "1.5", "2 * 3", "1 << 3", "1u3", "", "-", "u8",
    ] {
        assert_eq!(integer_element(unread), None, "{unread}");
    }
}

#[test]
fn an_indexed_value_or_a_longer_macro_name_is_not_the_literal_receiver() {
    for line in [
        "rows[0].iter().map(inc).collect::<Vec<_>>();",
        "my_vec![1, 2].into_iter().map(inc).collect::<Vec<_>>();",
    ] {
        assert!(synthetic_calls_in_line(line).is_empty(), "{line}");
    }
}

#[test]
fn refuses_unbounded_paths() {
    let line = "v.iter().map(|x| inc(x)).collect::<Vec<_>>();";
    assert!(synthetic_calls_in_line(line).is_empty());
}
