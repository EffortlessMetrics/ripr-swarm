use rows::padded;
use std::time::Duration;

#[test]
fn pads() {
    assert_eq!(padded(Duration::from_millis(2)), 4);
}
