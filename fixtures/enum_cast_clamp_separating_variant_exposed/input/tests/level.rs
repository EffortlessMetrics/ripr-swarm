use enum_cast_clamp_separating_variant_exposed::{Level, LevelFilter};

#[test]
fn filters_map_to_their_levels() {
    assert_eq!(Some(Level::Error), LevelFilter::Error.to_level());
    assert_eq!(None, LevelFilter::Off.to_level());
    assert_eq!(Some(Level::Debug), LevelFilter::Trace.to_level());
}
