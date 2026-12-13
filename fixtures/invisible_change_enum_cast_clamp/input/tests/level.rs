use invisible_change_enum_cast_clamp::{Level, LevelFilter};

#[test]
fn filters_map_to_their_levels() {
    assert_eq!(Some(Level::Error), LevelFilter::Error.to_level());
    assert_eq!(None, LevelFilter::Off.to_level());
    assert_eq!(Some(Level::Debug), LevelFilter::Debug.to_level());
}
