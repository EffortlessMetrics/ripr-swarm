//! The methods of a character, and those a byte shares with it (#21656).

use super::values::{Data, IntType, length, optional};

pub(super) fn method(name: &str, character: char, arguments: &[Data]) -> Option<Data> {
    let is = |holds| Some(Data::Bool(holds));
    match arguments {
        [] => match name {
            "is_alphabetic" => is(character.is_alphabetic()),
            "is_alphanumeric" => is(character.is_alphanumeric()),
            "is_numeric" => is(character.is_numeric()),
            "is_whitespace" => is(character.is_whitespace()),
            "is_control" => is(character.is_control()),
            "is_uppercase" => is(character.is_uppercase()),
            "is_lowercase" => is(character.is_lowercase()),
            "to_string" => Some(Data::Text(character.to_string())),
            "to_uppercase" => Some(list(character.to_uppercase())),
            "to_lowercase" => Some(list(character.to_lowercase())),
            "len_utf8" => length(character.len_utf8()),
            "to_ascii_uppercase" => Some(Data::Char(character.to_ascii_uppercase())),
            "to_ascii_lowercase" => Some(Data::Char(character.to_ascii_lowercase())),
            _ => is(in_ascii(name, character)?),
        },
        [Data::Char(other)] if name == "eq_ignore_ascii_case" => {
            is(character.eq_ignore_ascii_case(other))
        }
        // Another radix panics.
        [Data::Int(radix @ 2..=36, _)] if matches!(name, "to_digit" | "is_digit") => {
            let digit = character.to_digit(u32::try_from(*radix).ok()?);
            if name == "is_digit" {
                return is(digit.is_some());
            }
            let ty = IntType::named("u32");
            Some(optional(
                digit.map(|digit| Data::Int(i128::from(digit), ty)),
            ))
        }
        _ => None,
    }
}

/// A method of `u8` that asks what the character of its value asks.
pub(super) fn byte_method(
    name: &str,
    value: i128,
    ty: IntType,
    arguments: &[Data],
) -> Option<Data> {
    if !ty.is_byte() || !arguments.is_empty() {
        return None;
    }
    let byte = u8::try_from(value).ok()?;
    let byte_value = |byte: u8| Some(Data::Int(i128::from(byte), Some(ty)));
    match name {
        "to_ascii_uppercase" => byte_value(byte.to_ascii_uppercase()),
        "to_ascii_lowercase" => byte_value(byte.to_ascii_lowercase()),
        _ => Some(Data::Bool(in_ascii(name, char::from(byte))?)),
    }
}

fn in_ascii(name: &str, character: char) -> Option<bool> {
    Some(match name {
        "is_ascii" => character.is_ascii(),
        "is_ascii_alphabetic" => character.is_ascii_alphabetic(),
        "is_ascii_alphanumeric" => character.is_ascii_alphanumeric(),
        "is_ascii_digit" => character.is_ascii_digit(),
        "is_ascii_hexdigit" => character.is_ascii_hexdigit(),
        "is_ascii_lowercase" => character.is_ascii_lowercase(),
        "is_ascii_uppercase" => character.is_ascii_uppercase(),
        "is_ascii_punctuation" => character.is_ascii_punctuation(),
        "is_ascii_whitespace" => character.is_ascii_whitespace(),
        "is_ascii_control" => character.is_ascii_control(),
        "is_ascii_graphic" => character.is_ascii_graphic(),
        _ => return None,
    })
}

fn list(characters: impl Iterator<Item = char>) -> Data {
    Data::Array(characters.map(Data::Char).collect())
}
