use kase::{Plain, ToKebab, Word};

#[test]
fn lowers_words() {
    assert_eq!(Word::new("AB").to_kebab(), "ab");
}

#[test]
fn plain_keeps_case() {
    assert_eq!(Plain::new("A B").to_kebab(), "A-B");
}
