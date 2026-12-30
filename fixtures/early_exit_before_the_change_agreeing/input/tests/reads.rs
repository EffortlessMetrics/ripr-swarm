use rows::padded;

#[test]
fn pads() {
    assert_eq!(padded("2"), Ok(4));
}
