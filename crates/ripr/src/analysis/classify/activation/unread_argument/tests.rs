use super::{is_definite, reason};

fn bound_in(names: &'static [&'static str]) -> impl Fn(&str) -> bool {
    move |name| names.contains(&name)
}

#[test]
fn a_dereferenced_let_binding_is_one_definite_value() {
    assert!(is_definite("*q", bound_in(&["q"])));
}

#[test]
fn a_field_index_or_cast_of_a_let_binding_is_one_definite_value() {
    let bound = bound_in(&["p", "q"]);
    assert!(is_definite("p.qty", &bound));
    assert!(is_definite("q[0]", &bound));
    assert!(is_definite("q as u32", &bound));
    assert!(is_definite("&q", &bound));
}

#[test]
fn a_bare_rebound_name_is_one_definite_value() {
    assert!(is_definite("q", bound_in(&["q"])));
}

#[test]
fn a_variable_no_let_binds_is_not_definite() {
    assert!(!is_definite("age", bound_in(&["q"])));
    assert!(!is_definite("*age", bound_in(&[])));
}

#[test]
fn an_argument_mixing_a_let_binding_with_another_variable_is_not_definite() {
    assert!(!is_definite("q + step", bound_in(&["q"])));
}

#[test]
fn an_argument_that_reads_no_variable_is_not_definite() {
    let bound = bound_in(&["q"]);
    assert!(!is_definite("11", &bound));
    assert!(!is_definite("LIMIT", &bound_in(&[])));
    assert!(!is_definite("big_order()", &bound));
}

#[test]
fn the_reason_names_the_parameter_and_the_argument() {
    assert_eq!(
        reason("qty", " *q "),
        "a related test passes `qty` an argument (`*q`) whose value ripr does not read, so it cannot tell which side of the boundary that call reaches"
    );
}
