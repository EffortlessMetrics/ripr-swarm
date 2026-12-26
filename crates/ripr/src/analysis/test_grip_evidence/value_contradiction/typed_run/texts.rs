//! The methods of `str` and `String`, and what an iterator over parts of a
//! text gives (#21639).

use super::values::{Data, length, optional};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{AstNode, AstToken, ast};

/// The longest text a run builds.
const MAX_TEXT: usize = 1_024;

/// `text.name(..)`. The methods are those of the standard library, whose own
/// version gives the answer.
pub(super) fn method(name: &str, text: &str, arguments: &[Data]) -> Option<Data> {
    let part = |part: &str| Data::Text(part.to_string());
    let bounded = |built: String| (built.len() <= MAX_TEXT).then_some(Data::Text(built));
    match arguments {
        [] => Some(match name {
            "len" => return length(text.len()),
            "is_empty" => Data::Bool(text.is_empty()),
            "to_string" | "to_owned" | "as_str" => part(text),
            "trim" => part(text.trim()),
            "trim_start" => part(text.trim_start()),
            "trim_end" => part(text.trim_end()),
            "to_lowercase" => part(&text.to_lowercase()),
            "to_uppercase" => part(&text.to_uppercase()),
            "to_ascii_lowercase" => part(&text.to_ascii_lowercase()),
            "to_ascii_uppercase" => part(&text.to_ascii_uppercase()),
            "chars" => Data::Array(text.chars().map(Data::Char).collect()),
            "lines" => Data::Array(text.lines().map(part).collect()),
            "split_whitespace" => Data::Array(text.split_whitespace().map(part).collect()),
            _ => return None,
        }),
        [Data::Int(count, _)] if name == "repeat" => {
            let count = usize::try_from(*count).ok()?;
            let size = text.len().checked_mul(count)?;
            (size <= MAX_TEXT).then(|| part(&text.repeat(count)))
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
                "rsplit" => Data::Array(text.rsplit(pattern).map(part).collect()),
                "split_once" => optional(text.split_once(pattern).map(pair)),
                "rsplit_once" => optional(text.rsplit_once(pattern).map(pair)),
                "find" => optional(position(text.find(pattern))?),
                "rfind" => optional(position(text.rfind(pattern))?),
                _ => return None,
            })
        }
        [pattern, Data::Text(other)] if name == "replace" => {
            bounded(text.replace(&pattern.as_pattern()?, other))
        }
        _ => None,
    }
}

/// `left + right`.
pub(super) fn joined(left: &str, right: &str) -> Option<Data> {
    let joined = format!("{left}{right}");
    (joined.len() <= MAX_TEXT).then_some(Data::Text(joined))
}

/// `Some(None)` for a pattern that is nowhere in the text.
fn position(found: Option<usize>) -> Option<Option<Data>> {
    match found {
        Some(found) => Some(Some(length(found)?)),
        None => Some(None),
    }
}

/// A method of an iterator that no local holds, or of a list. `next` and
/// `nth` take parts out of an iterator, so a local one would hold others
/// afterwards.
pub(super) fn part_of(name: &str, parts: &[Data], arguments: &[Data]) -> Option<Data> {
    match (name, arguments) {
        ("next" | "first", []) => Some(optional(parts.first().cloned())),
        ("last", []) => Some(optional(parts.last().cloned())),
        ("count", []) => length(parts.len()),
        ("rev", []) => Some(Data::Array(parts.iter().rev().cloned().collect())),
        ("nth", [Data::Int(place, _)]) => {
            let place = usize::try_from(*place).ok()?;
            Some(optional(parts.get(place).cloned()))
        }
        _ => None,
    }
}

/// Whether the method takes parts out of the iterator it is called on.
pub(super) fn advances(name: &str) -> bool {
    matches!(name, "next" | "nth")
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
/// plain ones, one with blanks and capitals, and for each text that a version
/// spells a longer one that holds it twice, itself, and its other case.
pub(super) fn example_texts(inputs: usize, versions: [&str; 2]) -> Vec<String> {
    let most = match inputs {
        0 | 1 => 24,
        2 => 8,
        _ => 5,
    };
    let mut texts: Vec<String> = ["", "a", " A\u{c9}b "].map(str::to_string).into();
    let spelled: Vec<String> = versions.into_iter().flat_map(spelled_texts).collect();
    let within = spelled.iter().map(|text| format!("a{text}b{text}c"));
    let alone = spelled.iter().cloned();
    let cased = spelled.iter().map(|text| {
        let upper = text.to_uppercase();
        if upper == *text {
            text.to_lowercase()
        } else {
            upper
        }
    });
    for text in within.chain(alone).chain(cased) {
        if texts.len() == most {
            break;
        }
        if text.len() <= MAX_TEXT && !texts.contains(&text) {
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
