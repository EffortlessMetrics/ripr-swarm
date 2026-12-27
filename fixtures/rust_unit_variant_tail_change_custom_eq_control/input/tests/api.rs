use levels::{max_level, Level};

#[test]
fn max_level_is_debug() {
    assert_eq!(max_level(), Level::Debug);
}
