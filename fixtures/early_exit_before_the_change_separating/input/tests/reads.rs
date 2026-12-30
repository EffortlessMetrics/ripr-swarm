use rows::padded;

#[test]
fn pads() {
    assert_eq!(padded("3"), Ok(5));
}
