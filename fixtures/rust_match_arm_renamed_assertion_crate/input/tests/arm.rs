use pretty_assertions::assert_eq;

#[test]
fn one() {
    assert_eq!(probe::m(1), 10);
}
