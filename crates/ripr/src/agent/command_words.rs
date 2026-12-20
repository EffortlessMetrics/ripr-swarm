//! POSIX-style command-word tokenizer shared by the TypeScript package
//! reader and the first-PR output (#17146).
//!
//! It lives here rather than in `loop_commands` because that file is
//! path-included into unpublished xtask, which does not tokenize commands and
//! would see these items as dead code under its strict Clippy.

/// A POSIX-style shell word and whether any segment was quoted.
pub(crate) type CommandWord = (String, bool);

/// Split at selected unquoted separators, including those adjacent to words.
/// The rejection predicate also receives whether the character starts a word.
pub(crate) fn tokenize_command_words(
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
    while let Some(character) = chars.next() {
        match (quote, character) {
            (Some(active), value) if value == active => quote = None,
            (Some('"'), '\\') => current.push(chars.next()?),
            (Some(_), value) => current.push(value),
            (None, '\'' | '"') => {
                quote = Some(character);
                quoted_word = true;
                in_word = true;
            }
            (None, '\\') => {
                current.push(chars.next()?);
                in_word = true;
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
