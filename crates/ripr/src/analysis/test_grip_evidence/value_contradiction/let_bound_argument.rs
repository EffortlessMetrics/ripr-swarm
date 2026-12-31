//! #17956: an asserted owner call whose argument is a `let`-bound integer
//! literal (`let n = 0; assert_eq!(scale(n), 0)`) is the same call as
//! `scale(0)`. The equal-value reading (#8659) folds literal arguments only,
//! so a bound name used to leave the fold unread and the finding `exposed`
//! at an input that cannot tell the versions apart.
//!
//! #20188: the same holds when the name is passed more than once
//! (`price(a, a)`) or copied to another local first (`let b = a;`).
//!
//! Invisibility only: the resolved literal feeds readings that can only
//! withhold credit, this one and the joined-condition boundary (#20206), which
//! also resolves `true` and `false`. A name is resolved under a deliberately narrow rule, so
//! every other spelling keeps the unread fold and today's verdict.

mod computed;
pub(super) use computed::{ComputedArguments, parameter_types, passes_a_name};

use super::{is_ident_byte, whole_integer_literal};

/// `arguments` with each plain name replaced by the integer literal its one
/// immutable `let` binds in `body`. A name [`bound_literal`] does not
/// read is kept as it is.
pub(super) fn with_let_bound_literals(body: &str, arguments: Vec<String>) -> Vec<String> {
    with_let_bound_values(body, arguments, &|text| {
        whole_integer_literal(text).is_some()
    })
}

/// [`with_let_bound_literals`] for any literal `is_literal` accepts, so a
/// bound `true` or `false` is read under the same rule (#20206).
pub(in crate::analysis) fn with_let_bound_values(
    body: &str,
    arguments: Vec<String>,
    is_literal: &dyn Fn(&str) -> bool,
) -> Vec<String> {
    let mut masked = None;
    let names: Vec<String> = arguments
        .iter()
        .map(|argument| argument.trim().to_string())
        .collect();
    arguments
        .into_iter()
        .map(|argument| {
            let name = argument.trim();
            if !is_plain_name(name) || is_literal(name) {
                return argument;
            }
            let masked = masked
                .get_or_insert_with(|| crate::analysis::extract::mask_comments_and_strings(body));
            bound_literal(body, masked, name, &names, COPY_DEPTH, is_literal).unwrap_or(argument)
        })
        .collect()
}

/// How many `let b = a;` copies a name is followed through (#20188).
const COPY_DEPTH: usize = 4;

fn is_plain_name(text: &str) -> bool {
    text.bytes()
        .next()
        .is_some_and(|byte| !byte.is_ascii_digit())
        && text.bytes().all(is_ident_byte)
}

/// The literal `name` holds at the call whose arguments are
/// `arguments`.
///
/// The code of the body (`masked`: comments and strings erased, offsets kept)
/// must hold the name first as the binder of
/// `let name[: type] = <literal>;` (one `is_literal` accepts) and after that only as
///
/// - a whole argument of the one call (`price(a, a)`, #20188): as many
///   occurrences as `arguments` holds the name, written in one flat argument
///   list, so a second call, a pattern or an operand is not among them; and
/// - the whole initializer of another `let` (`let b = a;`, #20188), which
///   copies the value and leaves the name as it was.
///
/// That leaves no room for a `let mut`, a reassignment, a borrow, a shadowing
/// `let`, a loop variable, a closure parameter or a match binding, since each
/// would spell the name in another place. The block holding the `let` must
/// still be open at every such occurrence, so each is in the binding's scope.
/// An initializer that is itself a plain name is read through that name's own
/// binding under the same rule, up to `depth` copies.
fn bound_literal(
    body: &str,
    masked: &str,
    name: &str,
    arguments: &[String],
    depth: usize,
    is_literal: &dyn Fn(&str) -> bool,
) -> Option<String> {
    let mut occurrences = name_offsets(masked, name);
    let binder = occurrences.next()?;
    let before = masked.get(..binder)?.trim_end();
    let keyword = before.strip_suffix("let")?;
    if keyword.bytes().next_back().is_some_and(is_ident_byte) {
        return None;
    }
    // A `let` under a `cfg` attribute may be compiled out, and the name is
    // then whatever else is in scope. The attributes stand between the end of
    // the previous statement and the `let`, however they are spelled.
    let attributes = match keyword.rfind([';', '{', '}']) {
        Some(end) => keyword.get(end + 1..)?,
        None => keyword,
    };
    // A closer with no opener here means that end was inside an attribute, so
    // an earlier one is out of view.
    scope_depth(attributes, 0)?;
    if ["cfg", "cfg_attr"]
        .iter()
        .any(|attribute| name_offsets(attributes, attribute).next().is_some())
    {
        return None;
    }
    let after_name = binder + name.len();
    let statement_end = after_name + masked.get(after_name..)?.find(';')?;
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
    let expected = arguments
        .iter()
        .filter(|argument| argument.as_str() == name)
        .count();
    let mut uses: Vec<usize> = Vec::new();
    let mut scope = 0;
    let mut read_to = statement_end;
    for at in occurrences {
        scope = scope_depth(masked.get(read_to..at)?, scope)?;
        read_to = at;
        if !is_copy_initializer(masked, at, name) {
            uses.push(at);
            if uses.len() > expected {
                return None;
            }
        }
    }
    if uses.len() != expected {
        return None;
    }
    if let (Some(first), Some(last)) = (uses.first(), uses.last()) {
        let opens = masked.get(..*first)?.trim_end();
        let closes = masked.get(last + name.len()..)?.trim_start();
        if !(opens.ends_with('(') || opens.ends_with(','))
            || !(closes.starts_with(',') || closes.starts_with(')'))
            || masked
                .get(*first..*last)?
                .contains(['(', ')', '{', '}', '[', ']', ';', '|', '='])
        {
            return None;
        }
    }
    let literal = body
        .get(statement_end - initializer.len()..statement_end)?
        .trim();
    if is_literal(literal) {
        return Some(literal.to_string());
    }
    let source = masked
        .get(statement_end - initializer.len()..statement_end)?
        .trim();
    if depth == 0 || source == name || !is_plain_name(source) {
        return None;
    }
    bound_literal(body, masked, source, arguments, depth - 1, is_literal)
}

/// The delimiter depth after `text`, entered at `depth`, or `None` once a
/// delimiter opened before the `let` closes. Every kind counts: a `}` ends the
/// block that holds the `let`, and a `)` or `]` ends the macro input that only
/// spells it (`stringify!(let k = 2;)`).
fn scope_depth(text: &str, mut depth: usize) -> Option<usize> {
    for byte in text.bytes() {
        match byte {
            b'{' | b'(' | b'[' => depth += 1,
            b'}' | b')' | b']' => depth = depth.checked_sub(1)?,
            _ => {}
        }
    }
    Some(depth)
}

/// Whether the occurrence of `name` at `at` is the whole initializer of a
/// plain `let other[: type] = name;`.
fn is_copy_initializer(masked: &str, at: usize, name: &str) -> bool {
    let Some(after) = masked.get(at + name.len()..) else {
        return false;
    };
    if !after.trim_start().starts_with(';') {
        return false;
    }
    let Some(before) = masked.get(..at) else {
        return false;
    };
    let Some(head) = before.trim_end().strip_suffix('=') else {
        return false;
    };
    let statement = match head.rfind([';', '{', '}']) {
        Some(start) => head.get(start + 1..).unwrap_or(""),
        None => head,
    };
    let Some(pattern) = statement
        .trim_start()
        .strip_prefix("let")
        .filter(|rest| rest.starts_with(char::is_whitespace))
    else {
        return false;
    };
    let pattern = pattern.trim();
    let pattern = pattern.strip_prefix("mut ").unwrap_or(pattern).trim();
    let binder = match pattern.split_once(':') {
        Some((binder, ty)) => {
            if ty.trim().is_empty()
                || !ty
                    .trim()
                    .bytes()
                    .all(|byte| is_ident_byte(byte) || byte == b':')
            {
                return false;
            }
            binder.trim()
        }
        None => pattern,
    };
    is_plain_name(binder) && binder != name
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
