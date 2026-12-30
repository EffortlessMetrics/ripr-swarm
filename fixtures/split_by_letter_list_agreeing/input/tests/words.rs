use rows::words;

#[test]
fn splits_words() {
    assert_eq!(words("a-b"), ["a", "b"]);
}
