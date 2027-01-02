//! #23146: a field that the changed line only reads (`self.size + self.cap`).
//!
//! Its name confirms an assertion that names the field (`item.size`, or an
//! expected `Item { size: 9, .. }`). The same word given to something else
//! does not: a test local (`let size = item.total().to_string().len()`), or the
//! fields of the value the changed function is called on
//! (`Item { size: 9, cap: 5 }.total()`).

use super::mask_comments_and_strings;

/// Whether each of `lines` that names `token` only reads it as a field, and one
/// of them does. A line that writes the field changes it, and an assertion may
/// see that through any spelling.
pub(super) fn only_reads_field<'l>(lines: impl Iterator<Item = &'l str>, token: &str) -> bool {
    let mut named = false;
    for line in lines {
        let masked = mask_comments_and_strings(line);
        for at in mentions(&masked, token) {
            let rest = masked[at + token.len()..].trim_start();
            if !follows_dot(&masked[..at]) || rest.starts_with(['(', ':']) || is_written(rest) {
                return false;
            }
            named = true;
        }
    }
    named
}

fn is_written(rest: &str) -> bool {
    let assigned = rest
        .trim_start_matches(['+', '-', '*', '/', '%', '&', '|', '^', '<', '>'])
        .strip_prefix('=');
    let compared = ["==", "<=", ">="].iter().any(|sign| rest.starts_with(sign));
    assigned.is_some() && !compared
}

/// Whether some `let token = ..` in `body` holds neither the result of the
/// changed function nor something read from a field of that name, and no later
/// statement puts that result in it.
pub(super) fn is_another_local(body: &str, token: &str, owner: Option<&str>) -> bool {
    let masked = mask_comments_and_strings(body);
    mentions(&masked, token)
        .filter(|at| binds_here(&masked[..*at]))
        .filter_map(|at| {
            let rest = &masked[at + token.len()..];
            let bound = statement(rest);
            Some((bound.split_once('=')?.1, &rest[bound.len()..]))
        })
        .any(|(value, later)| {
            !mentions(value, token).any(|at| follows_dot(&value[..at]))
                && !owner.is_some_and(|owner| {
                    is_owner_result(value, owner) || receives_owner_result(later, token, owner)
                })
        })
}

/// Whether a statement of `text` other than an assertion names `token` beside a
/// call of `owner`: `sizes.push(item.total())`, `record(&mut size, item.total())`.
fn receives_owner_result(text: &str, token: &str, owner: &str) -> bool {
    text.split([';', '{', '}']).any(|part| {
        !part.trim_start().starts_with("assert")
            && mentions(part, token).next().is_some()
            && mentions(part, owner)
                .any(|at| part[at + owner.len()..].trim_start().starts_with('('))
    })
}

/// Whether `before` ends in `let` or `let mut`.
fn binds_here(before: &str) -> bool {
    let words: Vec<&str> = before
        .trim_end()
        .rsplit(|ch: char| !is_word(ch))
        .take(2)
        .collect();
    before.ends_with(char::is_whitespace)
        && matches!(words.as_slice(), ["let", ..] | ["mut", "let"])
}

/// Whether `value` is one call of `owner` and nothing done to its result, other
/// than taking it out of a `Result` or an `Option`.
fn is_owner_result(value: &str, owner: &str) -> bool {
    mentions(value, owner).any(|at| {
        let plain_before = without_groups(&value[..at])
            .chars()
            .all(|ch| is_word(ch) || ch.is_whitespace() || matches!(ch, '.' | ':' | '&'));
        let rest = value[at + owner.len()..].trim_start();
        if !rest.starts_with('(') {
            return false;
        }
        let mut rest = after_group(rest);
        loop {
            rest = rest.trim();
            if let Some(next) = rest.strip_prefix('?') {
                rest = next;
            } else if let Some(next) = [".unwrap", ".expect"]
                .iter()
                .find_map(|call| rest.strip_prefix(call))
                .filter(|next| next.starts_with('('))
            {
                rest = after_group(next);
            } else {
                return plain_before && rest.is_empty();
            }
        }
    })
}

/// `text` without its bracketed groups.
fn without_groups(text: &str) -> String {
    let mut depth = 0usize;
    text.chars()
        .filter(|ch| match ch {
            '(' | '[' | '{' => {
                depth += 1;
                false
            }
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                false
            }
            _ => depth == 0,
        })
        .collect()
}

/// Whether the method chain that opens `rest` calls `owner`.
fn chain_calls(mut rest: &str, owner: &str) -> bool {
    while let Some(next) = rest.trim_start().strip_prefix('.') {
        let next = next.trim_start();
        let name = next.split(|ch: char| !is_word(ch)).next().unwrap_or("");
        rest = next[name.len()..].trim_start();
        if name.is_empty() {
            return false;
        }
        if rest.starts_with('(') {
            if name == owner {
                return true;
            }
            rest = after_group(rest);
        }
    }
    false
}

/// `text` up to the `;` that ends its statement.
fn statement(text: &str) -> &str {
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => depth = depth.saturating_sub(1),
            ';' if depth == 0 => return &text[..at],
            _ => {}
        }
    }
    text
}

/// Whether `text`, which holds the word `token`, names the field where the
/// assertion may observe it. `another_local`: the test gives the bare word to
/// something else. A word that only stands in a string is left to the caller.
/// `in_closure`: the changed line reads the field inside a closure or beside a
/// struct literal ([`has_closure`]). The readings of the owner's result leave
/// most of those to this one, so an exact check of the whole result counts here.
pub(super) fn names_field(
    text: &str,
    token: &str,
    owner: Option<&str>,
    another_local: bool,
    in_closure: bool,
) -> bool {
    let masked = mask_comments_and_strings(text);
    let mut named = mentions(&masked, token).peekable();
    named.peek().is_none()
        || named.any(|at| match place_of(&masked, at, owner) {
            Place::Input => {
                in_closure && owner.is_some_and(|owner| pins_owner_result(&masked, owner))
            }
            Place::Literal => true,
            // `Pair::with(left, right).capacity()`, checked whole: these locals
            // are what the fields hold.
            Place::Built if owner.is_some_and(|owner| pins_owner_result(&masked, owner)) => true,
            Place::Built | Place::Elsewhere => !another_local || follows_dot(&masked[..at]),
        })
}

/// Whether `line` holds a closure, a `|` where a value starts, or a struct
/// literal (`W { p }.p.age`).
pub(super) fn has_closure(line: &str) -> bool {
    let masked = mask_comments_and_strings(line);
    let holds_literal = masked.match_indices('{').any(|(at, _)| {
        let before = masked[..at].trim_end();
        let name = before.rsplit(|ch: char| !is_word(ch)).next().unwrap_or("");
        name.starts_with(char::is_uppercase)
    });
    holds_literal
        || masked.match_indices('|').any(|(at, _)| {
            let before = masked[..at].trim_end();
            before.ends_with(['(', ',', '=', '{']) || before.ends_with("move") || before.is_empty()
        })
}

/// Whether `masked` is an `assert_eq!` with nothing but a call of `owner` on
/// one side. It reads the whole result, whatever the call is given.
fn pins_owner_result(masked: &str, owner: &str) -> bool {
    let Some(inside) = masked
        .trim_start()
        .strip_prefix("assert_eq!")
        .map(str::trim_start)
        .filter(|rest| rest.starts_with('('))
        .and_then(|rest| rest[1..rest.len() - after_group(rest).len()].strip_suffix(')'))
    else {
        return false;
    };
    let mut depth = 0usize;
    inside
        .split(|ch: char| {
            match ch {
                '(' | '[' | '{' => depth += 1,
                ')' | ']' | '}' => depth = depth.saturating_sub(1),
                _ => {}
            }
            ch == ',' && depth == 0
        })
        .take(2)
        .any(|side| is_owner_result(side, owner))
}

enum Place {
    /// In an argument of the changed function, or in the value it is called on.
    Input,
    /// In an argument of the call that makes the value it is called on.
    Built,
    /// A field of a struct literal or pattern.
    Literal,
    Elsewhere,
}

fn place_of(masked: &str, at: usize, owner: Option<&str>) -> Place {
    let mut in_literal = false;
    let mut depth = 0usize;
    for (open, ch) in masked[..at].char_indices().rev() {
        match ch {
            ')' | ']' | '}' => depth += 1,
            '(' | '[' | '{' if depth > 0 => depth -= 1,
            '(' => {
                let called = masked[..open].trim_end();
                if owner.is_some_and(|owner| {
                    called
                        .strip_suffix(owner)
                        .is_some_and(|before| !before.ends_with(is_word))
                }) {
                    return Place::Input;
                }
                if owner.is_some_and(|owner| chain_calls(after_group(&masked[open..]), owner)) {
                    return Place::Built;
                }
            }
            '{' if masked[..open].trim_end().ends_with(is_word) => {
                in_literal = true;
                if owner.is_some_and(|owner| chain_calls(after_group(&masked[open..]), owner)) {
                    return Place::Input;
                }
            }
            _ => {}
        }
    }
    if in_literal && !follows_dot(&masked[..at]) {
        Place::Literal
    } else {
        Place::Elsewhere
    }
}

/// What follows the bracket group that opens `text`.
fn after_group(text: &str) -> &str {
    let mut depth = 0usize;
    for (at, ch) in text.char_indices() {
        match ch {
            '(' | '[' | '{' => depth += 1,
            ')' | ']' | '}' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return &text[at + 1..];
                }
            }
            _ => {}
        }
    }
    ""
}

fn follows_dot(before: &str) -> bool {
    let before = before.trim_end();
    before.ends_with('.') && !before.ends_with("..")
}

fn is_word(ch: char) -> bool {
    ch == '_' || crate::analysis::is_name_letter(ch)
}

/// The places where `text` spells `token` as a whole word.
fn mentions<'t>(text: &'t str, token: &'t str) -> impl Iterator<Item = usize> + 't {
    text.match_indices(token)
        .map(|(at, _)| at)
        .filter(move |at| {
            !token.is_empty()
                && !text[..*at].ends_with(is_word)
                && !text[at + token.len()..].starts_with(is_word)
        })
}

#[cfg(test)]
mod tests;
