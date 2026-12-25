#![cfg(not(ripr_lib_test_skip = "analysis::name_letter"))]
use super::is_name_letter;

#[test]
fn letters_digits_and_accents_of_every_script_continue_a_name() {
    for name in [
        "etage1",
        "étage",
        "e\u{0301}tage",
        "日本",
        "हिन्दी",
        "עִבְרִית",
        "ไทย์",
        "が",
        "か\u{3099}",
    ] {
        assert!(name.chars().all(is_name_letter), "{name}");
    }
}

#[test]
fn punctuation_and_spaces_end_a_name() {
    for ch in " _$.-(\u{a0}\u{2028}\u{3000}→“’…、。«".chars() {
        assert!(!is_name_letter(ch), "{ch:?}");
        assert!(!is_name_letter(&ch), "{ch:?}");
    }
}
