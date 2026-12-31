#![cfg(not(ripr_lib_test_skip = "analysis::facts"))]
use super::*;

fn words(source: &str) -> Vec<String> {
    let mut words = BTreeSet::new();
    collect_macro_call_words(&mask_rust_comments_and_strings(source), &mut words);
    words.into_iter().collect()
}

#[test]
fn a_macro_parameter_after_a_declaring_word_is_a_given_name() {
    for source in [
        "macro_rules! m { ($n:ident) => { pub struct $n; } }",
        "macro_rules! m { ($n:ident) => { fn  $n() {} } }",
        "macro_rules! m { ($n:ident) => { struct$n; } }",
    ] {
        assert!(declares_a_given_name(source), "{source}");
    }
    for source in [
        "macro_rules! m { ($e:expr) => { run($e) } }",
        "macro_rules! m { ($e:expr) => { my_fn $e } }",
        "macro_rules! m { ($e:expr) => { my_fn$e } }",
    ] {
        assert!(!declares_a_given_name(source), "{source}");
    }
}

#[test]
fn only_words_inside_a_macro_call_can_be_given() {
    assert_eq!(words("struct Cap; make!(Lid);"), ["Lid"]);
    assert_eq!(words("make! { a, [B], (c) } fn d() {}"), ["B", "a", "c"]);
    assert_eq!(words("m::make!(r#type)"), ["r", "type"]);
    assert_eq!(
        words("macro_rules! two { () => { make!(Cap); } }"),
        ["Cap", "make"]
    );
    assert_eq!(words("vec![Cap, make!(Lid)]"), ["Lid"]);
    assert_eq!(words("run!(cap.over(5))"), ["5", "cap"]);
    assert_eq!(words("run!(a..b)"), ["a", "b"]);
    assert_eq!(words("if !(over) && a != (over) {}"), Vec::<String>::new());
    assert_eq!(words("make!(')', \")\", Cap)"), ["Cap"]);
    assert_eq!(words("make!(Cap"), ["Cap"]);
}
