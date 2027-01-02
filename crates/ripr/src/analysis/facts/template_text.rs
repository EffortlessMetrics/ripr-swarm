//! Code templates saved as `.rs` (#23142).
//!
//! Askama and Tera projects keep the Rust they generate as `x.rs` files with
//! `{% for .. %}` and `{{ name }}` in them, often below `src/`. Rust never
//! compiles such a file: a crate that loaded it would not build. So nothing in
//! it, a macro definition included, can reach a test.

use super::role_composition::{MountToken, mount_tokens};

/// Item keywords that a name must follow. `fn {` or `struct {` is an error
/// wherever it stands. `static` is left out: the tokens drop the apostrophe
/// of a lifetime, so `T: Send + 'static {` spells it too.
const NAMED_ITEMS: &[&str] = &["fn", "struct", "enum", "trait", "mod"];

/// Whether `source` holds template syntax that no file Rust compiles can
/// hold: `{%`, a `{#` comment, or an item keyword with `{` for its name.
///
/// A macro call and an attribute may hold any balanced tokens, so theirs do
/// not count, and a file that defines a `macro` or leaves such tokens open
/// gives no answer. A file that fails to parse for any other reason is no
/// template: Rust may accept what ripr's parser does not.
pub(in crate::analysis) fn is_code_template(source: &str) -> bool {
    if !source.contains('{') {
        return false;
    }
    let tokens = mount_tokens(source);
    let punct = |at: usize, mark: char| matches!(tokens.get(at), Some(MountToken::Punct(found)) if *found == mark);
    let mut at = 0;
    while at < tokens.len() {
        match &tokens[at] {
            MountToken::Punct('{') if punct(at + 1, '%') => return true,
            MountToken::Punct('{')
                if punct(at + 1, '#') && !punct(at + 2, '[') && !punct(at + 2, '!') =>
            {
                return true;
            }
            MountToken::Ident(word)
                if NAMED_ITEMS.contains(&word.as_str())
                    && punct(at + 1, '{')
                    // `struct r#fn {` names an item `fn`.
                    && !(at > 0 && punct(at - 1, '#')) =>
            {
                return true;
            }
            MountToken::Ident(word) if word == "macro" => return false,
            MountToken::Punct('!' | '#') => {
                match free_tokens_end(&tokens, at + 1) {
                    FreeTokens::None => at += 1,
                    FreeTokens::End(end) => at = end,
                    FreeTokens::Open => return false,
                }
                continue;
            }
            _ => {}
        }
        at += 1;
    }
    false
}

enum FreeTokens {
    /// No bracketed tokens follow.
    None,
    /// The index after the closing bracket.
    End(usize),
    /// The brackets never close.
    Open,
}

/// The bracketed tokens after the `!` of a macro call (`m!{`,
/// `macro_rules! m {`) or the `#` of an attribute (`#[`, `#![`).
fn free_tokens_end(tokens: &[MountToken], mut at: usize) -> FreeTokens {
    if matches!(
        tokens.get(at),
        Some(MountToken::Ident(_) | MountToken::Punct('!'))
    ) {
        at += 1;
    }
    if !matches!(tokens.get(at), Some(MountToken::Punct('(' | '[' | '{'))) {
        return FreeTokens::None;
    }
    let mut depth = 0usize;
    while let Some(token) = tokens.get(at) {
        at += 1;
        match token {
            MountToken::Punct('(' | '[' | '{') => depth += 1,
            MountToken::Punct(')' | ']' | '}') => {
                depth -= 1;
                if depth == 0 {
                    return FreeTokens::End(at);
                }
            }
            _ => {}
        }
    }
    FreeTokens::Open
}

#[cfg(test)]
mod tests;
