//! `JSON.stringify` and `JSON.parse` of plain data.

use super::budget;
use super::values::{Value, listed, text, whole};

/// The longest text `JSON.stringify` builds here.
const LENGTH_LIMIT: usize = 2_000;

/// The deepest list or object `JSON.parse` reads.
const DEPTH_LIMIT: usize = 50;

/// What the third argument of `JSON.stringify` puts before each level.
pub(super) fn indent(given: Option<&Value<'_>>) -> Option<String> {
    Some(match given {
        None | Some(Value::Undefined | Value::Null | Value::Bool(_)) => String::new(),
        Some(Value::Num(blanks)) => " ".repeat(whole(blanks.clamp(0.0, 10.0))),
        Some(Value::Str(by)) => by.chars().take(10).collect(),
        Some(_) => return None,
    })
}

pub(super) fn stringified(value: &Value<'_>, indent: &str) -> Option<String> {
    let mut out = String::new();
    write(value, indent, "\n", &mut out)?;
    Some(out)
}

/// `line` ends a line and starts the next one as deep as `value` stands.
fn write(value: &Value<'_>, indent: &str, line: &str, out: &mut String) -> Option<()> {
    budget::spend(1)?;
    if out.len() > LENGTH_LIMIT {
        return None;
    }
    let deeper = format!("{line}{indent}");
    let breaks = |out: &mut String, line: &str| {
        if !indent.is_empty() {
            out.push_str(line);
        }
    };
    match value {
        Value::Str(letters) => {
            out.push('"');
            for letter in letters.chars() {
                match letter {
                    '"' | '\\' => out.extend(['\\', letter]),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    letter if letter.is_ascii_control() && letter != '\u{7f}' => return None,
                    letter => out.push(letter),
                }
            }
            out.push('"');
        }
        Value::Num(number) if !number.is_finite() => out.push_str("null"),
        Value::Null | Value::Bool(_) | Value::Num(_) => out.push_str(&value.to_text()?),
        Value::Arr(items) => {
            out.push('[');
            for (at, item) in items.iter().enumerate() {
                if at > 0 {
                    out.push(',');
                }
                breaks(out, &deeper);
                match item {
                    Value::Undefined | Value::Hole => out.push_str("null"),
                    item => write(item, indent, &deeper, out)?,
                }
            }
            if !items.is_empty() {
                breaks(out, line);
            }
            out.push(']');
        }
        Value::Obj(members) => {
            out.push('{');
            let mut is_empty = true;
            for (name, value) in listed(members) {
                if name == "toJSON" {
                    return None;
                }
                if matches!(value, Value::Undefined) {
                    continue;
                }
                if !std::mem::take(&mut is_empty) {
                    out.push(',');
                }
                breaks(out, &deeper);
                write(&text(name)?, indent, &deeper, out)?;
                out.push_str(if indent.is_empty() { ":" } else { ": " });
                write(value, indent, &deeper, out)?;
            }
            if !is_empty {
                breaks(out, line);
            }
            out.push('}');
        }
        _ => return None,
    }
    Some(())
}

/// `None` for a text that is no JSON, on which JavaScript throws, and for one
/// this doesn't read.
pub(super) fn parsed<'a>(shown: &str) -> Option<Value<'a>> {
    budget::spend_letters(shown.len())?;
    let mut reader = Reader { rest: shown };
    let value = reader.value(0)?;
    reader.blanks();
    reader.rest.is_empty().then_some(value)
}

struct Reader<'t> {
    rest: &'t str,
}

impl<'t> Reader<'t> {
    fn blanks(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\n', '\r', '\t']);
    }

    /// Whether `mark` comes next; it is then passed over.
    fn takes(&mut self, mark: &str) -> bool {
        self.blanks();
        let rest = self.rest.strip_prefix(mark);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn value<'a>(&mut self, depth: usize) -> Option<Value<'a>> {
        budget::spend(1)?;
        if depth > DEPTH_LIMIT {
            return None;
        }
        if self.takes("[") {
            let mut items = Vec::new();
            if self.takes("]") {
                return Value::array(items);
            }
            loop {
                items.push(self.value(depth + 1)?);
                if self.takes("]") {
                    return Value::array(items);
                }
                self.takes(",").then_some(())?;
            }
        }
        if self.takes("{") {
            let mut members: Vec<(String, Value<'a>)> = Vec::new();
            if self.takes("}") {
                return Value::object(members);
            }
            loop {
                self.takes("\"").then_some(())?;
                let name = self.letters()?;
                self.takes(":").then_some(())?;
                let value = self.value(depth + 1)?;
                if name == "__proto__" {
                    return None;
                }
                budget::spend_names(members.len())?;
                match members.iter_mut().find(|(known, _)| *known == name) {
                    Some(slot) => slot.1 = value,
                    None => members.push((name, value)),
                }
                if self.takes("}") {
                    return Value::object(members);
                }
                self.takes(",").then_some(())?;
            }
        }
        if self.takes("\"") {
            return text(self.letters()?);
        }
        for (word, value) in [
            ("true", Value::Bool(true)),
            ("false", Value::Bool(false)),
            ("null", Value::Null),
        ] {
            if self.takes(word) {
                return Some(value);
            }
        }
        self.number().map(Value::Num)
    }

    /// The rest of a text whose first quote is read.
    fn letters(&mut self) -> Option<String> {
        let mut out = String::new();
        let mut letters = self.rest.char_indices();
        while let Some((at, letter)) = letters.next() {
            out.push(match letter {
                '"' => {
                    self.rest = self.rest.get(at + 1..)?;
                    return Some(out);
                }
                '\\' => match letters.next()?.1 {
                    letter @ ('"' | '\\' | '/') => letter,
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    _ => return None,
                },
                letter if letter.is_ascii_control() && letter != '\u{7f}' => return None,
                letter => letter,
            });
        }
        None
    }

    /// A number as JSON writes it: no `+`, no `.5`, no `5.`, no `01`.
    fn number(&mut self) -> Option<f64> {
        let end = self
            .rest
            .find(|letter: char| !matches!(letter, '0'..='9' | '.' | 'e' | 'E' | '+' | '-'))
            .unwrap_or(self.rest.len());
        let (written, rest) = self.rest.split_at_checked(end)?;
        let unsigned = written.strip_prefix('-').unwrap_or(written);
        let whole_end = unsigned
            .find(|letter: char| !letter.is_ascii_digit())
            .unwrap_or(unsigned.len());
        let (whole, after) = unsigned.split_at_checked(whole_end)?;
        let starts_well = !whole.is_empty() && (whole == "0" || !whole.starts_with('0'));
        let has_digit = |part: &str| part.starts_with(|letter: char| letter.is_ascii_digit());
        if !starts_well || after.strip_prefix('.').is_some_and(|part| !has_digit(part)) {
            return None;
        }
        self.rest = rest;
        written.parse().ok()
    }
}
