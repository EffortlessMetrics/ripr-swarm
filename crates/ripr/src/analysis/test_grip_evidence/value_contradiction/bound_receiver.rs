//! #20423: an asserted method call on a `let`-bound receiver (`let z =
//! ByteSize(0); assert_eq!(z.part(), 0)`) is the same call as
//! `ByteSize(0).part()`. The receiver reading (#19009, #18865) needs the
//! spelled-out receiver, so the bound name used to leave the call unread and
//! the finding `exposed` at a receiver that cannot tell the versions apart.
//!
//! Invisibility only: the resolved call feeds the one reading that can
//! withhold credit, and every spelling not read here keeps today's verdict.

use super::is_ident_byte;
use super::let_bound_argument::{is_plain_name, name_offsets, scope_depth};

/// `call` with its leading plain name replaced by the initializer its one
/// immutable `let` in `body` binds. `None` when `call` does not start with a
/// name and a `.`, or the binding is not read.
///
/// The code of the body (`masked`: comments and strings erased, offsets kept)
/// must hold the name first as the binder of `let name[: type] = <init>;`,
/// and after that only as the receiver of a field or method (`z.`) inside
/// the block that holds the `let`. A reassignment, a `&mut` borrow, a shadowing
/// `let`, a pattern, a loop variable and a closure parameter each spell the
/// name some other way. The name is not `mut`, and the caller reads only
/// integer fields, so no method called through it can change them.
pub(super) fn with_bound_receiver(body: &str, call: &str) -> Option<String> {
    let call = call.trim();
    let (name, rest) = call.split_at(call.find('.')?);
    let name = name.trim();
    if !is_plain_name(name) || name == "self" {
        return None;
    }
    let masked = crate::analysis::extract::mask_comments_and_strings(body);
    let mut occurrences = name_offsets(&masked, name);
    let binder = occurrences.next()?;
    let keyword = masked.get(..binder)?.trim_end().strip_suffix("let")?;
    if keyword.bytes().next_back().is_some_and(is_ident_byte) {
        return None;
    }
    // An attribute may compile the `let` out.
    let attributes = match keyword.rfind([';', '{', '}']) {
        Some(end) => keyword.get(end + 1..)?,
        None => keyword,
    };
    if attributes.contains('#') {
        return None;
    }
    let after_name = binder + name.len();
    let statement_end = after_name + masked.get(after_name..)?.find(';')?;
    let declaration = masked.get(after_name..statement_end)?;
    let equals = declaration.find('=')?;
    let annotation = declaration.get(..equals)?.trim();
    if !annotation.is_empty() && !annotation.starts_with(':') {
        return None;
    }
    let initializer = body.get(after_name + equals + 1..statement_end)?.trim();
    let mut scope = 0;
    let mut read_to = statement_end;
    for at in occurrences {
        scope = scope_depth(masked.get(read_to..at)?, scope)?;
        read_to = at;
        let next = masked.get(at + name.len()..)?.trim_start();
        if !next.starts_with('.') || next.starts_with("..") {
            return None;
        }
    }
    Some(format!("{initializer}{rest}"))
}
