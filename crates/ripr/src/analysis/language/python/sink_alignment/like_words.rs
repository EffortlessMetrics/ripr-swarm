//! Which words of a changed line an assertion reads in the same role.
//!
//! The changed-sink-token branch credits an assertion that spells a word of
//! the changed line. A word of a message is no such evidence: the line
//!
//! ```python
//! "The 'Content-Location' header must be a URI, but it was an IRI."
//! ```
//!
//! shares `Content` with `resp.headers["Content-Length"] == "12"`, which reads
//! another header and passes whatever the message says. So a word counts only
//! where both sides use it alike:
//!
//! - a name in the changed code is read by the same name in the assertion's
//!   code, by a string that is that name (`info["help"]`), or by a label in a
//!   printed value (`"<Item count=2>"`, `'{"count": 2}'`);
//! - a word that stands only inside a string of the changed line is read by an
//!   assertion that repeats the text (`match="must be a URI"`) or three words
//!   of it in a row, or that uses the whole string as a name.
//!
//! The reader only withholds this branch's credit. A line or an assertion it
//! cannot split into code and text keeps the word.

use super::super::has_identifier_boundary;
use super::oracle_text_observes_token;

/// The shortest repeated text that shows a message, not a common word.
const SHORTEST_REPEAT: usize = 3;
/// How many words in a row two texts share by more than chance.
const SHORTEST_PHRASE: usize = 3;

/// The words among `tokens` that `assertion` reads in the role they have on
/// the changed `line`.
pub(super) fn read_alike(line: &str, tokens: &[String], assertion: &str) -> Vec<String> {
    let (Some(line), Some(assertion)) = (Split::of(line), Split::of(assertion)) else {
        return tokens.to_vec();
    };
    tokens
        .iter()
        .filter(|token| assertion.reads(token, &line))
        .cloned()
        .collect()
}

/// Python text with its string contents taken out.
#[derive(Debug, Default, PartialEq, Eq)]
struct Split {
    /// The code, with every string replaced by a space. The expressions of an
    /// f-string stay.
    code: String,
    /// What the strings say.
    texts: Vec<Text>,
}

/// One string, or one literal part of an f-string.
#[derive(Debug, PartialEq, Eq)]
struct Text {
    said: String,
    whole: bool,
}

impl Split {
    fn reads(&self, token: &str, line: &Self) -> bool {
        if oracle_text_observes_token(&line.code, token) {
            return oracle_text_observes_token(&self.code, token)
                || self.texts.iter().any(|text| names(&text.said, token));
        }
        line.texts
            .iter()
            .filter(|text| text.said.contains(token))
            .any(|text| {
                let said = text.said.trim();
                is_name(said) && oracle_text_observes_token(&self.code, said)
                    || self.texts.iter().any(|read| repeats(read, text))
            })
    }

    /// `None` where a quote does not close on the text given, unless it is a
    /// triple quote, whose string runs on to a later line.
    fn of(text: &str) -> Option<Self> {
        let mut split = Self::default();
        let mut rest = text;
        while let Some(first) = rest.chars().next() {
            if first == '#' {
                // A comment is neither.
                rest = rest.find('\n').map_or("", |end| &rest[end..]);
            } else if matches!(first, '"' | '\'') {
                let prefix = split.take_prefix();
                rest = split.string(rest, first, &prefix)?;
            } else {
                split.code.push(first);
                rest = &rest[first.len_utf8()..];
            }
        }
        Some(split)
    }

    /// The letters before an opening quote, when they are a string prefix.
    fn take_prefix(&mut self) -> String {
        let start = self
            .code
            .rfind(|ch: char| !(ch.is_alphanumeric() || ch == '_'))
            .map_or(0, |at| {
                at + self.code[at..].chars().next().map_or(0, char::len_utf8)
            });
        let word = self.code[start..].to_ascii_lowercase();
        if matches!(
            word.as_str(),
            "r" | "b" | "u" | "f" | "rb" | "br" | "rf" | "fr"
        ) {
            self.code.truncate(start);
            return word;
        }
        String::new()
    }

    /// Read the string at the start of `rest`; gives what follows it.
    fn string<'t>(&mut self, rest: &'t str, quote: char, prefix: &str) -> Option<&'t str> {
        let triple = quote.to_string().repeat(3);
        let long = rest.starts_with(&triple);
        let open = if long { 3 } else { 1 };
        let body = &rest[open..];
        let mut end = None;
        let mut escaped = false;
        for (at, ch) in body.char_indices() {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '\n' && !long {
                return None;
            } else if ch == quote && (!long || body[at..].starts_with(&triple)) {
                end = Some(at);
                break;
            }
        }
        if end.is_none() && !long {
            return None;
        }
        let said = &body[..end.unwrap_or(body.len())];
        if prefix.contains('f') {
            self.formatted(said);
        } else {
            self.texts.push(Text {
                said: said.to_string(),
                whole: true,
            });
        }
        self.code.push(' ');
        Some(end.map_or("", |at| &body[at + open..]))
    }

    /// The literal parts of an f-string are text, its expressions are code.
    fn formatted(&mut self, said: &str) {
        let mut text = String::new();
        let part = |said: String| Text { said, whole: false };
        let mut depth = 0usize;
        let mut chars = said.chars().peekable();
        while let Some(ch) = chars.next() {
            match ch {
                '{' | '}' if depth == 0 && chars.peek() == Some(&ch) => {
                    chars.next();
                    text.push(ch);
                }
                '{' => {
                    depth += 1;
                    if depth == 1 {
                        self.texts.push(part(std::mem::take(&mut text)));
                        self.code.push(' ');
                    }
                }
                '}' if depth > 0 => {
                    depth -= 1;
                    self.code.push(' ');
                }
                _ if depth > 0 => self.code.push(ch),
                _ => text.push(ch),
            }
        }
        self.texts.push(part(text));
    }
}

fn is_name(text: &str) -> bool {
    !text.is_empty()
        && !text.starts_with(|ch: char| ch.is_ascii_digit())
        && text.chars().all(|ch| ch.is_alphanumeric() || ch == '_')
}

/// Whether a string of an assertion names `token`: it is the token, a dotted
/// path through it, or a printed value that labels something with it.
fn names(text: &str, token: &str) -> bool {
    if text.split('.').any(|part| part.trim() == token) && !text.trim().contains(' ') {
        return true;
    }
    text.match_indices(token).any(|(at, _)| {
        has_identifier_boundary(text, at, token.len())
            && text[at + token.len()..]
                .trim_start_matches(['"', '\'', '\\'])
                .trim_start()
                .starts_with(['=', ':'])
    })
}

/// Whether one text repeats the other. A regular expression repeats it with
/// any of its literal parts. A mere part of a string has to be a phrase.
fn repeats(read: &Text, said: &Text) -> bool {
    let tells = |part: &str, whole: bool| {
        part.len() >= SHORTEST_REPEAT && (whole || part.split_whitespace().count() > 1)
    };
    let (text, message) = (read.said.trim(), said.said.trim());
    if text == message && !text.is_empty() {
        return true;
    }
    if tells(message, said.whole) && holds_whole(text, message) {
        return true;
    }
    if shares_phrase(text, message) {
        return true;
    }
    let regular = |ch: char| "\\*+?()[]{}|^$".contains(ch);
    tells(text, read.whole) && holds_whole(message, text)
        || text
            .split(regular)
            .map(str::trim)
            .any(|part| tells(part, false) && holds_whole(message, part))
}

/// Whether both texts hold the same few words in a row. A value may stand in
/// the message where the pattern spells it out.
fn shares_phrase(text: &str, message: &str) -> bool {
    let (text, message): (Vec<&str>, Vec<&str>) = (
        text.split_whitespace().collect(),
        message.split_whitespace().collect(),
    );
    text.windows(SHORTEST_PHRASE)
        .any(|phrase| message.windows(SHORTEST_PHRASE).any(|said| said == phrase))
}

/// Whether `text` holds `part` without cutting a word of it.
fn holds_whole(text: &str, part: &str) -> bool {
    text.match_indices(part)
        .any(|(at, _)| has_identifier_boundary(text, at, part.len()))
}

#[cfg(test)]
mod tests;
