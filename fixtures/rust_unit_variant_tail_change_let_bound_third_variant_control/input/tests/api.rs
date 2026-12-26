use levels::{max_level, Level};

#[test]
fn max_level_is_off() {
    let level = max_level();
    assert_eq!(Level::Off, level, "{:?} expected", Level::Debug);
}
