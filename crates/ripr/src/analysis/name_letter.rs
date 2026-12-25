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

#[cfg(test)]
mod tests;
