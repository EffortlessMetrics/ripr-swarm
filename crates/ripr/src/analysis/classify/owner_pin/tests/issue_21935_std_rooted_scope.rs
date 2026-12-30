//! #21935: a later `std::assert_eq!` must not refuse an earlier assertion.

use super::*;

#[test]
fn a_later_std_assert_eq_does_not_refuse_an_earlier_assert_eq() {
    let body = "use demo::weight;\n\n#[test]\nfn weighs() {\n    assert_eq!(weight(4), 12);\n    std::assert_eq!(1, 1);\n}\n";
    assert_eq!(weight_refusal_nth(body, &[], None, 0), None);
}

#[test]
fn an_earlier_std_assert_eq_on_the_same_line_does_not_refuse_when_std_is_proved() {
    let body = "use demo::weight;\n\n#[test]\nfn weighs() {\n    std::assert_eq!(1, 1); assert_eq!(weight(4), 12);\n}\n";
    assert_eq!(weight_refusal_nth(body, &[], None, 0), None);
}

#[test]
fn a_later_std_assert_eq_does_not_refuse_under_crate_glob_import() -> Result<(), String> {
    let lib = "pub fn f(x: i32) -> i32 {\n    match x { 7 => 9, _ => 0 }\n}\n";
    let body = "use app::*;\n\n#[test]\nfn t() {\n    assert_eq!(f(7), 9);\n    std::assert_eq!(1, 1);\n}\n";
    let index = index(&[(LIB, lib), (TESTS, body)]);
    let test = index
        .tests()
        .iter()
        .find(|test| test.file == Path::new(TESTS))
        .ok_or("indexed test")?;
    assert_eq!(
        OwnerPinSyntax::default().refusal(test, &test.assertions[0], &index),
        None
    );
    Ok(())
}
