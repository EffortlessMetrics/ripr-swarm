crate::test_flags! {
    /// Flags for the impl checks below
    TestFlags
}

#[test]
fn cases() {
    let value: Vec<(&str, TestFlags)> = vec![("A", TestFlags::A), ("B", TestFlags::B)];
    assert!(value.contains(&("A", TestFlags::A)));
}
