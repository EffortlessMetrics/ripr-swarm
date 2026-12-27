//! #21840: a name in what a test passes the owner is not a read of what the
//! owner returns.
//!
//! `assert_eq!(V::new(1, u64::MAX).next(), None)` spells `V::new` in the
//! receiver of the owner call. The changed line `Some(V::new(self.a, b))`
//! spells it too, but the test builds its input there and the shared name
//! says nothing about the exit the call took. Bound with `let` first, the
//! same receiver shares no name with the assertion.
//!
//! This module blanks the inputs of every owner call in an assertion: the
//! receiver, the argument list, and the path before the owner's name
//! (`V::next(..)`). What is left (the expected side, and what the test reads
//! off the result) can still name the changed value. It narrows credit and
//! never adds any.

use crate::analysis::extract::mask_comments_and_strings;

/// The changed owner as an assertion can call it.
#[derive(Clone, Copy)]
pub(super) struct Callee<'a> {
    /// The bare name (`next`).
    pub(super) name: &'a str,
    /// The type of an associated function (`V`), when known.
    pub(super) impl_type: Option<&'a str>,
    /// A free function is never called on a receiver.
    pub(super) free: bool,
}

/// `text` with the inputs of every call of `owner` replaced by spaces.
pub(super) fn without_owner_call_inputs(text: &str, owner: Callee<'_>) -> String {
    let mut kept = text.to_string();
    if owner.name.is_empty() {
        return kept;
    }
    let masked = mask_comments_and_strings(text);
    for (at, _) in masked.match_indices(owner.name) {
        for (start, end) in input_ranges(&masked, at, owner).into_iter().flatten() {
            if kept.is_char_boundary(start) && kept.is_char_boundary(end) && start < end {
                kept.replace_range(start..end, &" ".repeat(end - start));
            }
        }
    }
    kept
}

/// Whether `name` in the changed text is a constant read as a value
/// (`subtotal * RATE`), not a type or path it is built through (`URL::new`,
/// `URL { .. }`) or a call.
pub(super) fn names_a_constant(expression: &str, name: &str) -> bool {
    super::super::argument_fold::is_const_like(name)
        && !expression.match_indices(name).any(|(at, _)| {
            expression[at + name.len()..]
                .trim_start()
                .starts_with(['(', ':', '{'])
        })
}

/// Macros of the standard library that hand control back to the next line,
/// or end the test.
const PLAIN_MACROS: [&str; 16] = [
    "assert",
    "assert_eq",
    "assert_ne",
    "debug_assert",
    "debug_assert_eq",
    "debug_assert_ne",
    "eprintln",
    "format",
    "matches",
    "panic",
    "println",
    "todo",
    "unimplemented",
    "unreachable",
    "vec",
    "write",
];

/// Whether a call of the function with source `body` may return without
/// evaluating one of its lines: an early exit, a branch, a loop, a closure,
/// a short-circuit operator, or a macro whose expansion is not known.
pub(in crate::analysis) fn may_skip_a_line(body: &str) -> bool {
    let masked = mask_comments_and_strings(body);
    if masked.contains(['?', '|']) || masked.contains("&&") {
        return true;
    }
    let bytes = masked.as_bytes();
    let mut at = 0;
    while at < bytes.len() {
        if !is_word(bytes[at]) {
            at += 1;
            continue;
        }
        let end = bytes[at..]
            .iter()
            .position(|byte| !is_word(*byte))
            .map_or(bytes.len(), |length| at + length);
        let word = &masked[at..end];
        let is_macro = bytes.get(end) == Some(&b'!') && bytes.get(end + 1) != Some(&b'=');
        if matches!(
            word,
            "return" | "break" | "continue" | "if" | "match" | "else" | "while" | "for" | "loop"
        ) || is_macro && !PLAIN_MACROS.contains(&word)
        {
            return true;
        }
        at = end;
    }
    false
}

/// The byte ranges of what comes before the owner's name at `at` (its
/// receiver or path) and of its argument list. `None` when the word there is
/// not a call that can run the owner.
fn input_ranges(masked: &str, at: usize, owner: Callee<'_>) -> Option<[(usize, usize); 2]> {
    let bytes = masked.as_bytes();
    let name_end = at + owner.name.len();
    if at > 0 && is_word(bytes[at - 1]) || bytes.get(name_end).copied().is_some_and(is_word) {
        return None;
    }
    let mut open = skip_space(bytes, name_end);
    if bytes[open..].starts_with(b"::") {
        let generics = skip_space(bytes, open + 2);
        if bytes.get(generics) != Some(&b'<') {
            return None;
        }
        open = skip_space(bytes, close_after(bytes, generics)? + 1);
    }
    if bytes.get(open) != Some(&b'(') {
        return None;
    }
    let arguments = (open + 1, close_after(bytes, open)?);
    let before = masked[..at].trim_end();
    let head = if let Some(path) = before.strip_suffix("::") {
        let start = operand_start(masked, before.len());
        let qualifier = path.trim_end();
        let qualifier = &qualifier[word_start(bytes, qualifier.len())..];
        // `Other::new(..)` is not the owner `V::new(..)`. A qualifier that
        // ends in generics or an `<V as T>` cast names no plain type here.
        let other_type = qualifier.starts_with(|first: char| first.is_ascii_uppercase())
            && qualifier != "Self"
            && owner.impl_type != Some(qualifier);
        if other_type {
            return None;
        }
        (start, before.len())
    } else if before.ends_with('.') && !before.ends_with("..") {
        if owner.free {
            return None;
        }
        (operand_start(masked, before.len()), before.len() - 1)
    } else {
        (at, at)
    };
    Some([head, arguments])
}

/// The start of the path or postfix chain that ends at `end`, just after its
/// last `.` or `::`. Text it cannot read ends the walk, which leaves the
/// rest as it is.
fn operand_start(masked: &str, end: usize) -> usize {
    let mut start = end;
    loop {
        let before = masked[..start].trim_end();
        let at = if before.ends_with("::") {
            before.len() - 2
        } else if before.ends_with('.') && !before.ends_with("..") {
            before.len() - 1
        } else {
            return start;
        };
        let Some(next) = link_start(masked, at) else {
            return at;
        };
        start = next;
    }
}

/// The start of the one chain link that ends at `end`: a name with its
/// generics, call or index brackets and `?`.
fn link_start(masked: &str, end: usize) -> Option<usize> {
    let bytes = masked.as_bytes();
    let mut at = masked[..end].trim_end().len();
    let mut read_any = false;
    loop {
        match at.checked_sub(1).map(|last| bytes[last]) {
            Some(b'?') => at -= 1,
            Some(b'!') if read_any => at -= 1,
            Some(b')' | b']') => at = open_before(bytes, at - 1)?,
            Some(b'}') if !read_any => {
                let open = open_before(bytes, at - 1)?;
                // `V { a: 1 }` puts a space before its brace.
                let head = masked[..open].trim_end().len();
                at = if head > 0 && is_word(bytes[head - 1]) {
                    head
                } else {
                    open
                };
            }
            Some(b'>') => {
                at = open_before(bytes, at - 1)?;
                // The `::` of `Vec::<u8>` belongs to this link.
                if masked[..at].ends_with("::") {
                    at -= 2;
                }
            }
            Some(last) if is_word(last) => return Some(word_start(bytes, at)),
            _ => return read_any.then_some(at),
        }
        read_any = true;
    }
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_' || !byte.is_ascii()
}

fn word_start(bytes: &[u8], end: usize) -> usize {
    bytes[..end]
        .iter()
        .rposition(|byte| !is_word(*byte))
        .map_or(0, |at| at + 1)
}

fn skip_space(bytes: &[u8], from: usize) -> usize {
    bytes[from..]
        .iter()
        .position(|byte| !byte.is_ascii_whitespace())
        .map_or(bytes.len(), |at| from + at)
}

/// The bracket that closes the one at `open`.
fn close_after(bytes: &[u8], open: usize) -> Option<usize> {
    let (opener, closer) = pair_of(bytes[open])?;
    let mut depth = 0usize;
    for (at, byte) in bytes.iter().enumerate().skip(open) {
        if *byte == opener {
            depth += 1;
        } else if *byte == closer && !(closer == b'>' && bytes[at - 1] == b'-') {
            depth -= 1;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

/// The bracket that opens the one at `close`.
fn open_before(bytes: &[u8], close: usize) -> Option<usize> {
    let (opener, closer) = pair_of(bytes[close])?;
    let mut depth = 0usize;
    for at in (0..=close).rev() {
        if bytes[at] == closer && !(closer == b'>' && at > 0 && bytes[at - 1] == b'-') {
            depth += 1;
        } else if bytes[at] == opener {
            depth = depth.checked_sub(1)?;
            if depth == 0 {
                return Some(at);
            }
        }
    }
    None
}

fn pair_of(bracket: u8) -> Option<(u8, u8)> {
    match bracket {
        b'(' | b')' => Some((b'(', b')')),
        b'[' | b']' => Some((b'[', b']')),
        b'{' | b'}' => Some((b'{', b'}')),
        b'<' | b'>' => Some((b'<', b'>')),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{Callee, may_skip_a_line, names_a_constant, without_owner_call_inputs};

    #[test]
    fn only_a_straight_line_body_always_runs_its_lines() -> Result<(), String> {
        for (body, expected) in [
            ("fn new(n: u64) -> Self { Num(n % 360) }", false),
            (
                "fn f(n: u64) -> S { assert!(n != 0, \"why? if | else\"); S::new(n) }",
                false,
            ),
            (
                "fn f(n: u64) -> Option<S> { let b = n.checked_add(1)?; Some(S::new(b)) }",
                true,
            ),
            (
                "fn f(n: u64) -> S { if n > 9 { return S::zero(); } S::new(n) }",
                true,
            ),
            (
                "fn f(n: u64) -> S { match n { 0 => S::zero(), n => S::new(n) } }",
                true,
            ),
            (
                "fn f(n: Option<u64>) -> Option<S> { n.map(|n| S::new(n)) }",
                true,
            ),
            ("fn f(n: u64) -> R { ensure!(n < 9); Ok(S::new(n)) }", true),
            ("fn f(a: bool, n: u64) -> bool { a && ok(S::new(n)) }", true),
        ] {
            if may_skip_a_line(body) != expected {
                return Err(format!("{body}: expected {expected}"));
            }
        }
        Ok(())
    }

    #[test]
    fn a_type_in_capitals_is_not_a_constant() -> Result<(), String> {
        for (text, name, expected) in [
            ("subtotal * RATE", "RATE", true),
            ("Some(limits::RATE)", "RATE", true),
            ("Some(URL::new(a))", "URL", false),
            ("Some(URL { a })", "URL", false),
            ("Some(Url::new(a))", "Url", false),
        ] {
            if names_a_constant(text, name) != expected {
                return Err(format!("{text}: {name} expected {expected}"));
            }
        }
        Ok(())
    }

    #[test]
    fn only_the_inputs_of_an_owner_call_are_blanked() -> Result<(), String> {
        let method = Callee {
            name: "next",
            impl_type: Some("V"),
            free: false,
        };
        let free = Callee {
            name: "next",
            impl_type: None,
            free: true,
        };
        for (owner, text, expected) in [
            (method, "V::new(1, m(2)).next(), None", ".next(), None"),
            (
                method,
                "Some(V::new(1)), a::V::new(1).next()",
                "Some(V::new(1)), .next()",
            ),
            (method, "V { a: 1, b: 2 }.next(), None", ".next(), None"),
            (
                method,
                "Vec::<V>::new()[0]\n    .next().a, 3",
                ".next().a, 3",
            ),
            (
                method,
                "vec![V::new(1)].pop()?.next(), None",
                ".next(), None",
            ),
            (
                method,
                "V::next(&V::new(1)), V::new(2)",
                "next( ), V::new(2)",
            ),
            (method, "(a > V::new(1).next())", "(a > .next())"),
            (
                method,
                "w.next_up(V::new(1)), None",
                "w.next_up(V::new(1)), None",
            ),
            (
                method,
                "W::next(V::new(1)), None",
                "W::next(V::new(1)), None",
            ),
            (
                free,
                "next::<u8>(V::new(\"é)\")), None",
                "next::<u8>( ), None",
            ),
            (free, "crate::m::next(V::new(1)), None", "next( ), None"),
            (free, "V::new(1).next(), None", "V::new(1).next(), None"),
        ] {
            let squeeze = |text: &str| text.split_whitespace().collect::<String>();
            let got = without_owner_call_inputs(text, owner);
            if squeeze(&got) != squeeze(expected) || got.len() != text.len() {
                return Err(format!("{text}: expected `{expected}`, got `{got}`"));
            }
        }
        Ok(())
    }
}
