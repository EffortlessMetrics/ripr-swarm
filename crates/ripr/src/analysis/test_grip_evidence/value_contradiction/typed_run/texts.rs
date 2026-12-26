//! The methods of `str` and `String` (#21639).

use super::values::{Data, length, optional};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, AstToken, ast};

/// The longest text a run builds.
pub(super) const MAX_TEXT: usize = 1_024;

/// `text.name(..)`. The methods are those of the standard library, whose own
/// version gives the answer.
pub(super) fn method(name: &str, text: &str, arguments: &[Data]) -> Option<Data> {
    let part = |part: &str| Data::Text(part.to_string());
    match arguments {
        [] => Some(match name {
            "len" => return length(text.len()),
            "is_empty" => Data::Bool(text.is_empty()),
            "to_string" | "to_owned" | "as_str" | "as_ref" => part(text),
            "trim" => part(text.trim()),
            "trim_start" => part(text.trim_start()),
            "trim_end" => part(text.trim_end()),
            "to_lowercase" => part(&text.to_lowercase()),
            "to_uppercase" => part(&text.to_uppercase()),
            "to_ascii_lowercase" => part(&text.to_ascii_lowercase()),
            "to_ascii_uppercase" => part(&text.to_ascii_uppercase()),
            "chars" => Data::Array(text.chars().map(Data::Char).collect()),
            "char_indices" => {
                let parts = text.char_indices();
                let parts =
                    parts.map(|(at, part)| Some(Data::Tuple(vec![length(at)?, Data::Char(part)])));
                Data::Array(parts.collect::<Option<_>>()?)
            }
            "lines" => Data::Array(text.lines().map(part).collect()),
            "split_whitespace" => Data::Array(text.split_whitespace().map(part).collect()),
            _ => return None,
        }),
        [Data::Int(count, _)] if name == "repeat" => {
            let count = usize::try_from(*count).ok()?;
            let size = text.len().checked_mul(count)?;
            (size <= MAX_TEXT).then(|| part(&text.repeat(count)))
        }
        [Data::Int(at, _)] if name == "split_at" => {
            // Inside a character it panics.
            let (before, after) = text.split_at_checked(usize::try_from(*at).ok()?)?;
            Some(Data::Tuple(vec![part(before), part(after)]))
        }
        [Data::Int(most, _), pattern] if matches!(name, "splitn" | "rsplitn") => {
            let most = usize::try_from(*most).ok()?;
            let pattern = &pattern.as_pattern()?;
            Some(Data::Array(if name == "splitn" {
                text.splitn(most, pattern).map(part).collect()
            } else {
                text.rsplitn(most, pattern).map(part).collect()
            }))
        }
        [Data::Text(other)] if name == "eq_ignore_ascii_case" => {
            Some(Data::Bool(text.eq_ignore_ascii_case(other)))
        }
        [Data::Char(pattern)] if name == "trim_matches" => Some(part(text.trim_matches(*pattern))),
        [pattern] => {
            let pattern = &pattern.as_pattern()?;
            let pair = |(before, after): (&str, &str)| Data::Tuple(vec![part(before), part(after)]);
            Some(match name {
                "starts_with" => Data::Bool(text.starts_with(pattern)),
                "ends_with" => Data::Bool(text.ends_with(pattern)),
                "contains" => Data::Bool(text.contains(pattern)),
                "strip_prefix" => optional(text.strip_prefix(pattern).map(part)),
                "strip_suffix" => optional(text.strip_suffix(pattern).map(part)),
                "trim_start_matches" => part(text.trim_start_matches(pattern)),
                "trim_end_matches" => part(text.trim_end_matches(pattern)),
                "split" => Data::Array(text.split(pattern).map(part).collect()),
                "matches" => Data::Array(text.matches(pattern).map(part).collect()),
                "split_inclusive" => Data::Array(text.split_inclusive(pattern).map(part).collect()),
                "split_terminator" => {
                    Data::Array(text.split_terminator(pattern).map(part).collect())
                }
                "rsplit" => Data::Array(text.rsplit(pattern).map(part).collect()),
                "split_once" => optional(text.split_once(pattern).map(pair)),
                "rsplit_once" => optional(text.rsplit_once(pattern).map(pair)),
                "find" => optional(position(text.find(pattern))?),
                "rfind" => optional(position(text.rfind(pattern))?),
                _ => return None,
            })
        }
        [pattern, Data::Text(other)] if name == "replace" => {
            let replaced = text.replace(&pattern.as_pattern()?, other);
            bounded(&replaced).then_some(Data::Text(replaced))
        }
        [pattern, Data::Text(other), Data::Int(most, _)] if name == "replacen" => {
            let most = usize::try_from(*most).ok()?;
            let replaced = text.replacen(&pattern.as_pattern()?, other, most);
            bounded(&replaced).then_some(Data::Text(replaced))
        }
        _ => None,
    }
}

/// `text.name(pattern)` for a closure that holds for each of `characters`, and
/// for no other character of the text.
pub(super) fn by_character(name: &str, text: &str, characters: &[char]) -> Option<Data> {
    let part = |part: &str| Data::Text(part.to_string());
    Some(match name {
        "split" => Data::Array(text.split(characters).map(part).collect()),
        "matches" => Data::Array(text.matches(characters).map(part).collect()),
        "trim_matches" => part(text.trim_matches(characters)),
        "trim_start_matches" => part(text.trim_start_matches(characters)),
        "trim_end_matches" => part(text.trim_end_matches(characters)),
        "starts_with" => Data::Bool(text.starts_with(characters)),
        "ends_with" => Data::Bool(text.ends_with(characters)),
        "contains" => Data::Bool(text.contains(characters)),
        "find" => optional(position(text.find(characters))?),
        "rfind" => optional(position(text.rfind(characters))?),
        _ => return None,
    })
}

/// Whether a text is short enough to go on with.
pub(super) fn bounded(text: &str) -> bool {
    text.len() <= MAX_TEXT
}

/// `left + right`.
pub(super) fn joined(left: &str, right: &str) -> Option<Data> {
    let joined = format!("{left}{right}");
    bounded(&joined).then_some(Data::Text(joined))
}

/// `Some(None)` for a pattern that is nowhere in the text.
fn position(found: Option<usize>) -> Option<Option<Data>> {
    match found {
        Some(found) => Some(Some(length(found)?)),
        None => Some(None),
    }
}

impl Data {
    /// A text or a character as the pattern of a search. Each method above
    /// treats a character as the text that holds it alone.
    fn as_pattern(&self) -> Option<String> {
        match self {
            Data::Text(text) => Some(text.clone()),
            Data::Char(character) => Some(character.to_string()),
            _ => None,
        }
    }
}

/// The texts tried to find a call that tells two versions apart: empty and
/// plain ones, one with blanks and capitals, or numbers for a version that
/// parses, and for each text that a version spells a longer one that holds it
/// twice, itself, its other case, and one that starts and ends with it.
pub(super) fn example_texts(inputs: usize, versions: [&str; 2]) -> Vec<String> {
    let most = match inputs {
        0 | 1 => 24,
        2 => 8,
        _ => 5,
    };
    let mut texts: Vec<String> = ["", "a", " A\u{c9}b "].map(str::to_string).into();
    if versions.iter().any(|version| version.contains("parse")) {
        texts.truncate(1);
        texts.extend([" 7 ", "12", "-3.5", "true", "-4", "0"].map(str::to_string));
    }
    let asks = |word: &str| versions.iter().any(|version| version.contains(word));
    if asks("numeric") || asks("digit") {
        texts.push("7z8".to_string());
    }
    // Another number, or none, in each other radix.
    if asks("from_str_radix") {
        texts.push("12".to_string());
    }
    // One that another of these equals in all but its case.
    if asks("case") {
        texts.push("A".to_string());
    }
    let spelled: Vec<String> = versions.into_iter().flat_map(spelled_texts).collect();
    let within = spelled.iter().map(|text| format!("a{text}b{text}c"));
    let around = spelled.iter().map(|text| format!("{text}b{text}"));
    let alone = spelled.iter().cloned();
    let cased = spelled.iter().map(|text| {
        let upper = text.to_uppercase();
        if upper == *text {
            text.to_lowercase()
        } else {
            upper
        }
    });
    // Its first and its last character are not the same.
    let uneven = std::iter::once("ab".to_string());
    for text in within.chain(alone).chain(cased).chain(around).chain(uneven) {
        if texts.len() == most {
            break;
        }
        if bounded(&text) && !texts.contains(&text) {
            texts.push(text);
        }
    }
    texts
}

/// The string and character literals of a function.
fn spelled_texts(function: &str) -> Vec<String> {
    let Some(parse) = parse_clean_source_file_memoized(function) else {
        return Vec::new();
    };
    let tokens = parse.tree().syntax().descendants_with_tokens();
    tokens
        .filter_map(|element| element.into_token())
        .filter_map(|token| match ast::String::cast(token.clone()) {
            Some(text) => Some(text.value().ok()?.into_owned()),
            None => Some(ast::Char::cast(token)?.value().ok()?.to_string()),
        })
        .filter(|text| !text.is_empty())
        .collect()
}
