//! #17956: an asserted owner call whose argument is a `let`-bound integer
//! literal (`let n = 0; assert_eq!(scale(n), 0)`) is the same call as
//! `scale(0)`. The equal-value reading (#8659) folds literal arguments only,
//! so a bound name used to leave the fold unread and the finding `exposed`
//! at an input that cannot tell the versions apart.
//!
//! Invisibility only: the resolved literal feeds the one reading that can
//! withhold credit. A name is resolved under a deliberately narrow rule, so
//! every other spelling keeps the unread fold and today's verdict.

use super::{block_stays_open, is_ident_byte, whole_integer_literal};

/// `arguments` with each plain name replaced by the integer literal its one
/// immutable `let` binds in `body`. A name [`bound_integer_literal`] does not
/// read is kept as it is.
pub(super) fn with_let_bound_literals(body: &str, arguments: Vec<String>) -> Vec<String> {
    let mut masked = None;
    arguments
        .into_iter()
        .map(|argument| {
            let name = argument.trim();
            if !is_plain_name(name) {
                return argument;
            }
            let masked = masked
                .get_or_insert_with(|| crate::analysis::extract::mask_comments_and_strings(body));
            bound_integer_literal(body, masked, name).unwrap_or(argument)
        })
        .collect()
}

fn is_plain_name(text: &str) -> bool {
    text.bytes()
        .next()
        .is_some_and(|byte| !byte.is_ascii_digit())
        && text.bytes().all(is_ident_byte)
}

/// The integer literal `name` holds at its one use in `body`.
///
/// The code of the body (`masked`: comments and strings erased, offsets kept)
/// must hold the name exactly twice: first as the binder of
/// `let name[: type] = <integer literal>;`, then as the use. Two occurrences
/// leave no room for a `let mut`, a reassignment, a borrow, a shadowing
/// `let`, a loop variable, a closure parameter or a match binding, since each
/// would spell the name again. The block holding the `let` must still be open
/// at the use, so the use is in the binding's scope.
fn bound_integer_literal(body: &str, masked: &str, name: &str) -> Option<String> {
    let mut occurrences = name_offsets(masked, name);
    let (binder, usage) = (occurrences.next()?, occurrences.next()?);
    if occurrences.next().is_some() {
        return None;
    }
    let before = masked.get(..binder)?.trim_end();
    let keyword = before.strip_suffix("let")?;
    if keyword.bytes().next_back().is_some_and(is_ident_byte) {
        return None;
    }
    let after_name = binder + name.len();
    let statement_end = after_name + masked.get(after_name..usage)?.find(';')?;
    let declaration = masked.get(after_name..statement_end)?.trim_start();
    let initializer_at = match declaration.strip_prefix(':') {
        Some(annotated) => {
            let equals = annotated.find('=')?;
            statement_end - annotated.len() + equals
        }
        None => statement_end - declaration.len(),
    };
    let initializer = masked
        .get(initializer_at..statement_end)?
        .strip_prefix('=')?;
    if initializer.starts_with('=') {
        return None;
    }
    if !block_stays_open(masked.get(statement_end..usage)?) {
        return None;
    }
    let literal = body
        .get(statement_end - initializer.len()..statement_end)?
        .trim();
    whole_integer_literal(literal)?;
    Some(literal.to_string())
}

/// The byte offsets of the whole-identifier occurrences of `name` in `text`.
pub(super) fn name_offsets<'a>(text: &'a str, name: &'a str) -> impl Iterator<Item = usize> + 'a {
    text.match_indices(name).filter_map(move |(at, _)| {
        let bytes = text.as_bytes();
        let starts = at == 0 || !bytes.get(at - 1).copied().is_some_and(is_ident_byte);
        let ends = !bytes
            .get(at + name.len())
            .copied()
            .is_some_and(is_ident_byte);
        (starts && ends).then_some(at)
    })
}
