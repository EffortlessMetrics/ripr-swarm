use super::{arguments_skip_guards, strip_leading_nullish_guards};

fn params(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| name.to_string()).collect()
}

#[test]
fn leading_nullish_guards_are_stripped_with_their_parameter_positions() {
    let owner_params = params(&["value", "minimum", "maximum"]);
    let body = "\n  if (maximum == null) {\n    maximum = minimum;\n    minimum = 0;\n  }\n";
    assert_eq!(
        strip_leading_nullish_guards(body, &owner_params),
        Some(("\n".to_string(), vec![2]))
    );
    let strict = "if (maximum === undefined) { maximum = 1; } const x = 1;";
    assert_eq!(
        strip_leading_nullish_guards(strict, &owner_params),
        Some((" const x = 1;".to_string(), vec![2]))
    );
}

#[test]
fn a_guard_with_an_else_or_on_a_non_parameter_refuses() {
    let owner_params = params(&["value", "maximum"]);
    assert_eq!(
        strip_leading_nullish_guards(
            "if (maximum == null) { maximum = 1; } else { maximum = 2; }",
            &owner_params
        ),
        None
    );
    assert_eq!(
        strip_leading_nullish_guards("if (other == null) { maximum = 1; }", &owner_params),
        None
    );
}

#[test]
fn other_leading_statements_end_the_scan_without_a_guard() {
    let owner_params = params(&["value", "maximum"]);
    assert_eq!(
        strip_leading_nullish_guards("if (maximum > 3) { maximum = 1; }", &owner_params),
        Some(("if (maximum > 3) { maximum = 1; }".to_string(), vec![]))
    );
}

#[test]
fn only_non_nullish_literal_arguments_skip_a_guard() {
    let call = |args: &[&str]| params(args);
    assert!(arguments_skip_guards(&call(&["3", "0", "5"]), &[2]));
    assert!(arguments_skip_guards(&call(&["3", "0", "-5.5"]), &[2]));
    assert!(arguments_skip_guards(&call(&["3", "0", "'x'"]), &[2]));
    assert!(!arguments_skip_guards(
        &call(&["3", "0", "undefined"]),
        &[2]
    ));
    assert!(!arguments_skip_guards(&call(&["3", "0", "null"]), &[2]));
    assert!(!arguments_skip_guards(&call(&["3", "0", "max"]), &[2]));
    assert!(!arguments_skip_guards(&call(&["3", "5"]), &[2]));
}
