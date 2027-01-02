use rows::check;

#[test]
fn reports_a_long_line() {
    let error = check("long").unwrap_err();
    assert_eq!(error.code, 5);
    assert_eq!(error.text, "line too long");
}
