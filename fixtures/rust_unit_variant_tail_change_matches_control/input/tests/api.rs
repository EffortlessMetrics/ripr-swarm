use levels::{max_level, Level};

#[test]
fn max_level_is_verbose() {
    assert!(matches!(max_level(), Level::Debug | Level::Trace));
}
