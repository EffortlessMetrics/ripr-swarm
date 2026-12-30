//! String methods that lay out or re-case an ASCII text.

use super::{MAX_SIZE, Value};

/// A call of one of them. `None` for a method not read here.
pub(super) fn method(text: &str, name: &str, arguments: &[Value]) -> Option<Value> {
    let string = |text: String| Some(Value::Str(text));
    match (name, arguments) {
        ("title", []) => {
            let mut inside_word = false;
            string(
                text.chars()
                    .map(|letter| {
                        let cased = if inside_word {
                            letter.to_ascii_lowercase()
                        } else {
                            letter.to_ascii_uppercase()
                        };
                        inside_word = letter.is_ascii_alphabetic();
                        cased
                    })
                    .collect(),
            )
        }
        ("swapcase", []) => string(
            text.chars()
                .map(|letter| {
                    if letter.is_ascii_uppercase() {
                        letter.to_ascii_lowercase()
                    } else {
                        letter.to_ascii_uppercase()
                    }
                })
                .collect(),
        ),
        ("ljust" | "rjust" | "center", [Value::Int(width)]) => padded(text, name, *width, " "),
        ("ljust" | "rjust" | "center", [Value::Int(width), Value::Str(fill)])
            if fill.len() == 1 =>
        {
            padded(text, name, *width, fill)
        }
        ("index" | "rindex", [Value::Str(part)]) => {
            // A missing part raises.
            let at = if name == "index" {
                text.find(part.as_str())?
            } else {
                text.rfind(part.as_str())?
            };
            i128::try_from(at).ok().map(Value::Int)
        }
        ("rsplit", [Value::Str(at)]) if !at.is_empty() => split_from_the_right(text, at, None),
        ("rsplit", [Value::Str(at), Value::Int(most)]) if !at.is_empty() && *most >= 0 => {
            split_from_the_right(text, at, Some(usize::try_from(*most).ok()?))
        }
        ("splitlines", []) if !text.contains(OTHER_LINE_ENDS) => Some(Value::List(
            text.split_terminator('\n')
                .map(|line| Value::Str(line.to_string()))
                .collect(),
        )),
        _ => None,
    }
}

/// What `str.splitlines()` also takes as the end of a line.
const OTHER_LINE_ENDS: [char; 6] = ['\r', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}'];

fn padded(text: &str, name: &str, width: i128, fill: &str) -> Option<Value> {
    let width = usize::try_from(width.max(0)).ok()?;
    if width > MAX_SIZE {
        return None;
    }
    let missing = width.saturating_sub(text.len());
    let left = match name {
        "ljust" => 0,
        "rjust" => missing,
        // The odd one goes left when the width is odd.
        _ => missing / 2 + (missing & width & 1),
    };
    let (left, right) = (fill.repeat(left), fill.repeat(missing - left));
    Some(Value::Str(format!("{left}{text}{right}")))
}

fn split_from_the_right(text: &str, at: &str, most: Option<usize>) -> Option<Value> {
    let mut parts: Vec<&str> = match most {
        None => text.rsplit(at).collect(),
        Some(most) => text.rsplitn(most.checked_add(1)?, at).collect(),
    };
    parts.reverse();
    Some(Value::List(
        parts
            .into_iter()
            .map(|part| Value::Str(part.to_string()))
            .collect(),
    ))
}

#[cfg(test)]
mod tests;
