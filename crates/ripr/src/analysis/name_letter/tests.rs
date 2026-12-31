#![cfg(not(ripr_lib_test_skip = "analysis::name_letter"))]
use super::{folds_to_itself, is_name_byte_at, is_name_letter, starts_value_name};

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
    }
}

#[test]
fn a_settled_letter_has_no_second_spelling() {
    use super::is_settled_name_letter;
    assert!("aZ9éßяΩ値".chars().all(is_settled_name_letter));
    assert!(!"\u{301}\u{212a}ｋ _→".chars().any(is_settled_name_letter));
}

#[test]
fn a_value_name_starts_with_a_letter_that_is_not_uppercase() {
    assert!("aéπя日ह".chars().all(starts_value_name));
    assert!(!"AÉΠЯ1_ (".chars().any(starts_value_name));
}

#[test]
fn a_byte_answers_for_its_whole_character() {
    let text = "é→e\u{0301}\u{a0}日_1 \u{1d400}";
    for (start, ch) in text.char_indices() {
        for at in start..start + ch.len_utf8() {
            assert_eq!(
                is_name_byte_at(text.as_bytes(), at),
                is_name_letter(ch) || ch == '_',
                "{ch:?}"
            );
        }
    }
    assert!(!is_name_byte_at(text.as_bytes(), text.len()));
    assert!(!is_name_byte_at(b"\xc3", 0));
}

#[test]
fn only_letters_that_python_keeps_fold_to_themselves() {
    for name in [
        "price",
        "größe",
        "naïve_x",
        "имя",
        "値段",
        "Ωmega",
        "ひらがな",
        "이름",
    ] {
        assert!(name.chars().all(folds_to_itself), "{name}");
    }
    // Fullwidth, the Kelvin sign, a ligature, the long s, a separate accent, a
    // fullwidth low line, a letter-like symbol and a conjoining jamo.
    for ch in [
        'ｋ', '\u{212A}', 'ﬁ', 'ſ', '\u{0301}', '＿', '𝓀', '\u{0132}', '\u{11A8}', '\u{3099}',
    ] {
        assert!(!folds_to_itself(ch), "{ch:?}");
    }
}
