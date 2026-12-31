use rows::padded;

#[test]
fn pads() {
    assert_eq!(padded(&["a", "b"]), 4);
}
