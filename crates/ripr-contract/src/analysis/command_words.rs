//! POSIX-style command-word tokenizer shared by the TypeScript package
//! reader and the first-PR output (#17146).
//!
//! It is a module of its own rather than part of `ripr`'s
//! `agent::loop_commands` because that file is path-included into unpublished
//! xtask, which does not tokenize commands and would see these items as dead
//! code under its strict Clippy. It sits in this crate so the TypeScript
//! adapter can read it without the `ripr` facade (#14199).

/// A POSIX-style shell word and whether any segment was quoted.
pub type CommandWord = (String, bool);

/// Split at selected unquoted separators, including those adjacent to words.
/// The rejection predicate also receives whether the character starts a word.
///
/// A backslash-newline pair is a line continuation and is removed, outside
/// quotes and inside double quotes. An `&` that belongs to a redirection
/// (`2>&1`, `0<&0`, `&>out`) stays in its word and is never offered to
/// `separator`: the command it sits in still receives an appended argument.
pub fn tokenize_command_words(
    command: &str,
    reject_unquoted: impl Fn(char, bool) -> bool,
    separator: impl Fn(char) -> bool,
) -> Option<Vec<Vec<CommandWord>>> {
    let mut commands = Vec::new();
    let mut words = Vec::new();
    let mut current = String::new();
    let mut quoted_word = false;
    let mut in_word = false;
    let mut quote: Option<char> = None;
    let mut chars = command.chars();
    // The previous character when it was read unquoted and unescaped.
    let mut previous_plain: Option<char> = None;
    while let Some(character) = chars.next() {
        let before = previous_plain.take();
        match (quote, character) {
            (Some(active), value) if value == active => quote = None,
            (Some('"'), '\\') => {
                if let Some(escaped) = escaped_character(&mut chars)? {
                    current.push(escaped);
                }
            }
            (Some(_), value) => current.push(value),
            (None, '\'' | '"') => {
                quote = Some(character);
                quoted_word = true;
                in_word = true;
            }
            (None, '\\') => {
                if let Some(escaped) = escaped_character(&mut chars)? {
                    current.push(escaped);
                    in_word = true;
                }
            }
            (None, '&')
                if matches!(before, Some('>' | '<')) || chars.clone().next() == Some('>') =>
            {
                current.push('&');
                in_word = true;
                previous_plain = Some('&');
            }
            (None, value) if reject_unquoted(value, !in_word) => return None,
            (None, value) if value.is_whitespace() || separator(value) => {
                if in_word {
                    words.push((std::mem::take(&mut current), quoted_word));
                }
                if separator(value) {
                    commands.push(std::mem::take(&mut words));
                }
                quoted_word = false;
                in_word = false;
            }
            (None, value) => {
                current.push(value);
                in_word = true;
                previous_plain = Some(value);
            }
        }
    }
    if quote.is_some() {
        return None;
    }
    if in_word {
        words.push((current, quoted_word));
    }
    commands.push(words);
    Some(commands)
}

/// The character a backslash escapes, `Some(None)` for a line continuation
/// (backslash, then a newline or a carriage return and newline), which the
/// shell removes, and `None` when the backslash ends the text.
fn escaped_character(chars: &mut std::str::Chars<'_>) -> Option<Option<char>> {
    match chars.next()? {
        '\n' => Some(None),
        '\r' if chars.clone().next() == Some('\n') => {
            chars.next();
            Some(None)
        }
        escaped => Some(Some(escaped)),
    }
}
