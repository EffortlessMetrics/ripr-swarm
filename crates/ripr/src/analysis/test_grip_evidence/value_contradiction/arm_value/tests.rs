use super::*;

#[test]
fn a_closed_value_is_read_at_the_declared_return_type() {
    for (text, ty) in [
        ("\"gold\"", "&'static str"),
        ("\"\"", "&str"),
        ("'b'", "char"),
        ("0.5", "f64"),
        ("-1e3", "f32"),
        ("Tier::Gold", "Tier"),
        ("crate::tier::Tier::Gold", "Tier"),
    ] {
        assert!(closed_value(text, ty).is_some(), "{text}: {ty}");
    }
    for (text, ty) in [
        // An escape may spell the same value as another text.
        ("\"a\\n\"", "&str"),
        ("'\\u{61}'", "char"),
        ("\"a\" , \"b\"", "&str"),
        ("0.5f32", "f64"),
        ("7", "u32"),
        ("true", "bool"),
        ("Other::Gold", "Tier"),
        ("SubTier::Gold", "Tier"),
        ("Tier::of(1)", "Tier"),
        ("Tier::Gold", "Option<Tier>"),
        ("Gold", "Tier"),
    ] {
        assert_eq!(closed_value(text, ty), None, "{text}: {ty}");
    }
}

#[test]
fn equal_values_are_one_value_whatever_their_text() {
    let float = |text| closed_value(text, "f64");
    let same = |left, right| match (float(left), float(right)) {
        (Some(left), Some(right)) => Some(same_value(&left, &right)),
        _ => None,
    };
    assert_eq!(same("0.5", "0.50"), Some(true));
    assert_eq!(same("0.0", "-0.0"), Some(true));
    assert_eq!(same("0.5", "0.25"), Some(false));
}
