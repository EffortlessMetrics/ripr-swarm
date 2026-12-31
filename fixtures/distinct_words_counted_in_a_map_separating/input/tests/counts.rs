use rows::padded;

#[test]
fn pads() {
    assert_eq!(padded(&["a"]), 3);
}
