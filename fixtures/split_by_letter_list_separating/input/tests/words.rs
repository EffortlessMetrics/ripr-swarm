use rows::words;

#[test]
fn splits_words() {
    assert_eq!(words("a_b"), ["a", "b"]);
}
