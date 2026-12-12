use kase::to_kebab;

#[test]
fn lowers_words() {
    assert_eq!(to_kebab("AB"), "ab");
}
