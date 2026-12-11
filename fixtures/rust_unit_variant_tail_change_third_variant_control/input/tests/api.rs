use levels::{max_level, Level};

#[test]
fn max_level_is_off() {
    assert_eq!(max_level(), Level::Off);
}
