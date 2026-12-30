//! Further calls of a changed method on one captured line (#22962).
//!
//! `assert_eq!((l.over(50), l.over(10)), ..)` gives the method two inputs. The
//! name alone does not say that two receivers have the same type, so a further
//! call is read only when its receiver is written like the first one and the
//! text between them does not bind that name again.

/// The arguments of each `receiver.name(..)` of `text` after the first one,
/// for the calls on the first one's receiver whose result is not only stored.
pub(in crate::analysis) fn further_method_call_rows(text: &str, name: &str) -> Vec<Vec<String>> {
    if name.is_empty() || text.matches(name).nth(1).is_none() {
        return Vec::new();
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(text);
    let mut sites = masked.match_indices(name).filter_map(|(at, _)| {
        let after = masked.get(at + name.len()..)?;
        let open = at + name.len() + (after.len() - after.trim_start().len());
        // A call, not a longer name that ends or starts alike.
        masked.get(open..)?.starts_with('(').then_some((at, open))
    });
    let Some((first, _)) = sites.next() else {
        return Vec::new();
    };
    let Some(receiver) = receiver_before(&masked, first) else {
        return Vec::new();
    };
    sites
        .take_while(|(at, _)| {
            masked
                .get(first..*at)
                .is_some_and(|between| keeps_receiver(between, receiver))
        })
        .filter(|(at, _)| receiver_before(&masked, *at) == Some(receiver))
        .filter(|(at, _)| !stores_result(&masked, *at))
        .filter_map(|(_, open)| {
            super::call_arguments(&format!("{name}{}", text.get(open..)?), name)
        })
        .collect()
}

fn word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// Whether the statement of the call at `at` puts the result in a variable
/// (`let b = l.over(10);`, `b = l.over(10);`) before anything checks it. No
/// reader here follows that variable to an assertion, so the call shows an
/// input that ran, not one whose result a test looks at.
fn stores_result(masked: &str, at: usize) -> bool {
    let before = masked.get(..at).unwrap_or(masked);
    let statement = before
        .rfind([';', '{', '}'])
        .map_or(before, |end| &before[end + 1..]);
    let binds = statement
        .split(|ch: char| !word_char(ch))
        .any(|word| word == "let");
    let assigns = statement.split_once('=').is_some_and(|(target, value)| {
        !value.starts_with(['=', '>'])
            && target
                .trim()
                .trim_end_matches(['+', '-', '*', '/', '%', '|', '&', '^'])
                .trim_end()
                .chars()
                .all(|ch| word_char(ch) || matches!(ch, '.' | '[' | ']' | '*'))
    });
    binds || assigns
}

/// The plain receiver written before the method name at `at`: a variable, or
/// fields of one (`self.limits`). `None` for any other expression.
fn receiver_before(masked: &str, at: usize) -> Option<&str> {
    let before = masked.get(..at)?.strip_suffix('.')?;
    let receiver = before
        .rfind(|ch: char| !word_char(ch) && ch != '.')
        .map_or(before, |end| {
            before[end..].trim_start_matches(|ch: char| !word_char(ch) && ch != '.')
        });
    // `x().l.over(..)` and `T::l.over(..)` name another value.
    let start = before.len() - receiver.len();
    let own = !before[..start].ends_with([')', ']', '}', '?', ':', '"', '\'']);
    let plain = receiver
        .split('.')
        .all(|part| part.starts_with(|ch: char| ch.is_alphabetic() || ch == '_'));
    (own && plain).then_some(receiver)
}

/// Whether every mention of the receiver's variable in `between` only reads
/// a member: `l.over(..)`, not `let l =`, `|l|` or `l = other`.
fn keeps_receiver(between: &str, receiver: &str) -> bool {
    let variable = receiver.split('.').next().unwrap_or(receiver);
    between.match_indices(variable).all(|(at, _)| {
        let rest = &between[at + variable.len()..];
        let whole = !between[..at].ends_with(|ch: char| word_char(ch) || ch == '.')
            && !rest.starts_with(word_char);
        !whole || rest.is_empty() || rest.starts_with('.')
    })
}

#[cfg(test)]
mod tests;
