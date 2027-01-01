//! The one answer to "can this character stand inside a name?".
//!
//! Rust, Python and JavaScript accept letters of every script in a name.
//! A reader that only knew ASCII letters cut `étage` into `é` and `tage`, or
//! missed the name, and its verdict could change with the spelling (#21281).

use std::borrow::Borrow;

/// Whether `ch` is a letter, a digit or a mark that continues a name.
///
/// `_`, and `$` in JavaScript, are the caller's to add. A mark is the accent
/// of a decomposed letter (`e` followed by U+0301), a vowel sign, or one of
/// the two joiners JavaScript allows.
pub(crate) fn is_name_letter(ch: impl Borrow<char>) -> bool {
    let ch = *ch.borrow();
    ch.is_alphanumeric()
        || matches!(ch,
            '\u{0300}'..='\u{036F}'
            | '\u{0483}'..='\u{0487}'
            | '\u{0591}'..='\u{05BD}'
            | '\u{064B}'..='\u{0669}'
            | '\u{093C}' | '\u{094D}'
            | '\u{09BC}' | '\u{09CD}'
            | '\u{0A3C}' | '\u{0A4D}'
            | '\u{0ABC}' | '\u{0ACD}'
            | '\u{0B3C}' | '\u{0B4D}'
            | '\u{0BCD}' | '\u{0C4D}'
            | '\u{0CBC}' | '\u{0CCD}'
            | '\u{0D4D}' | '\u{0DCA}'
            | '\u{0E47}'..='\u{0E4E}'
            | '\u{0EC8}'..='\u{0ECE}'
            | '\u{1AB0}'..='\u{1ABD}'
            | '\u{1DC0}'..='\u{1DFF}'
            | '\u{200C}' | '\u{200D}'
            | '\u{20D0}'..='\u{20DC}'
            | '\u{3099}' | '\u{309A}'
            | '\u{FE20}'..='\u{FE2F}')
}

/// Whether `ch` continues a name and has one spelling only.
///
/// Rust composes a name before it compares it, so `é` and `e` followed by
/// U+0301 name the same item. A check that accepts a whole name and then
/// compares it as written takes this rule, and refuses a name that the source
/// can also spell another way.
pub(crate) fn is_settled_name_letter(ch: char) -> bool {
    is_name_letter(ch) && folds_to_itself(ch)
}

/// Whether `ch` starts a name that Rust's casing lints expect of a value.
///
/// A local, parameter or function starts with a lowercase letter, or with a
/// letter of a script that has no case. A type or constant starts with an
/// uppercase one. `_` is the caller's to add.
pub(crate) fn starts_value_name(ch: char) -> bool {
    ch.is_alphabetic() && !ch.is_uppercase()
}

/// Whether byte `at` of a text's `bytes` belongs to a letter of a name or `_`.
///
/// Most byte readers may take every byte outside ASCII for a letter, which
/// also keeps them on whole characters. Where the character can be a blank
/// that Rust accepts (U+0085, U+2028), a single byte cannot tell.
pub(crate) fn is_name_byte_at(bytes: &[u8], at: usize) -> bool {
    let Some(byte) = bytes.get(at) else {
        return false;
    };
    if byte.is_ascii() {
        return byte.is_ascii_alphanumeric() || *byte == b'_';
    }
    let start = (at.saturating_sub(3)..=at)
        .rev()
        .find(|start| !(0x80..0xc0).contains(&bytes[*start]))
        .unwrap_or(at);
    (at + 1..=(start + 4).min(bytes.len()))
        .find_map(|end| std::str::from_utf8(&bytes[start..end]).ok())
        .and_then(|text| text.chars().next())
        .is_some_and(is_name_letter)
}

/// Whether Python can only mean `ch` itself when `ch` stands in a name.
///
/// Python folds a name by NFKC, so a fullwidth `ｋ` or the Kelvin sign spells
/// `k`, and a letter with a separate accent spells the letter that has it. A
/// reader that compares names as they are written must refuse those. The
/// letters below fold to themselves and combine with none of each other, so
/// `größe`, `имя` and `値段` can be compared as written. Any other character
/// outside ASCII answers `false`: that is the safe side.
pub(crate) fn folds_to_itself(ch: char) -> bool {
    ch.is_ascii()
        || matches!(ch,
            '\u{00C0}'..='\u{00FF}'
            | '\u{0100}'..='\u{0131}'
            | '\u{0134}'..='\u{013E}'
            | '\u{0141}'..='\u{0148}'
            | '\u{014A}'..='\u{017E}'
            | '\u{0386}'
            | '\u{0388}'..='\u{03CE}'
            | '\u{0400}'..='\u{0481}'
            | '\u{048A}'..='\u{052F}'
            | '\u{05D0}'..='\u{05EA}'
            | '\u{0620}'..='\u{064A}'
            | '\u{0E01}'..='\u{0E30}'
            | '\u{3041}'..='\u{3096}'
            | '\u{30A1}'..='\u{30FA}'
            | '\u{30FC}'..='\u{30FE}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7A3}')
}

#[cfg(test)]
mod tests;
