#[test]
fn parses() {
    assert_eq!("m".parse::<demo::facade::Unit>().unwrap(), demo::facade::Unit::Mega);
}
