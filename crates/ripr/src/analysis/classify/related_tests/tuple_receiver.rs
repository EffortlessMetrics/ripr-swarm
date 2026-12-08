//! A receiver bound by a tuple pattern (#17397).
//!
//! `let (s, _r) = bounded::<i32>(1); s.try_send(..)` is the idiomatic channel
//! API. A typed `let s: Sender<i32> = ..` already types its receiver; this
//! reading types the same receiver when it is one element of a flat tuple
//! pattern, from either of two compiler-checked sources and nothing else:
//!
//! - the binding's own annotation is a tuple type of the same arity, and the
//!   element at the receiver's position names the owner's type, by the same
//!   unqualified rule a plain annotation follows
//!   (`let (s, r): (Sender<i32>, Receiver<i32>) = ..`);
//! - the initializer is one call of a bare free-function path (turbofish
//!   allowed, no qualifier, nothing after the call) to the workspace's only
//!   function of that name, whose declared return type is a tuple of the same
//!   arity with the owner's type at the receiver's position. The declaration
//!   checks are the ones a single-value factory gets: a body, not `async`,
//!   no free `self`, and no type parameter spelled like the owner's type.
//!
//! The pattern must be flat: every element is a plain identifier (with
//! optional `mut`/`ref`) or `_`. A rest element (`..`), a nested tuple, a
//! sub-pattern binding (`s @ ..`) or a `let`-`else` relates nothing, since
//! the receiver's position or its type would then need inference this
//! reading does not do. Any other initializer (a method chain, a `?`, a
//! qualified or associated call, a macro) also relates nothing.

use ra_ap_syntax::ast::{self, HasName};

/// A tuple-element factory request travels through the shared `factory`
/// probe as its type argument: `"(k/n"` asks whether the free function named
/// by the probe's name argument returns an `n`-tuple whose element `k` is the
/// owner's type. A real type spelling never starts with `(`.
const TUPLE_ELEMENT_REQUEST: char = '(';

pub(super) fn tuple_element_request(position: usize, arity: usize) -> String {
    format!("{TUPLE_ELEMENT_REQUEST}{position}/{arity}")
}

/// The `(position, arity)` a [`tuple_element_request`] spells, if `ty` is one.
pub(super) fn parse_tuple_element_request(ty: &str) -> Option<(usize, usize)> {
    let (position, arity) = ty.strip_prefix(TUPLE_ELEMENT_REQUEST)?.split_once('/')?;
    Some((position.parse().ok()?, arity.parse().ok()?))
}

/// The receiver's position in a flat tuple pattern and the pattern's arity.
/// `None` when the pattern is not flat or does not bind `name` exactly once.
pub(in crate::analysis::classify) fn flat_tuple_position(
    pattern: &ast::TuplePat,
    name: &str,
) -> Option<(usize, usize)> {
    let unraw = |text: &str| text.trim_start_matches("r#").to_string();
    let mut position = None;
    let mut arity = 0usize;
    for (index, field) in pattern.fields().enumerate() {
        arity = index + 1;
        match field {
            ast::Pat::WildcardPat(_) => {}
            ast::Pat::IdentPat(binding) => {
                if binding.at_token().is_some() || binding.pat().is_some() {
                    return None;
                }
                let bound = binding.name()?;
                if unraw(&bound.text().to_string()) == unraw(name) {
                    if position.is_some() {
                        return None;
                    }
                    position = Some(index);
                }
            }
            _ => return None,
        }
    }
    position.map(|position| (position, arity))
}

/// The element at `position` of a tuple type with exactly `arity` elements.
pub(in crate::analysis::classify) fn tuple_type_element(
    ty: &ast::Type,
    position: usize,
    arity: usize,
) -> Option<ast::Type> {
    let ast::Type::TupleType(tuple) = ty else {
        return None;
    };
    let fields: Vec<ast::Type> = tuple.fields().collect();
    if fields.len() != arity {
        return None;
    }
    fields.into_iter().nth(position)
}

/// The bare free-function name of an initializer written as exactly one call
/// `head(..)` or `head::<..>(..)`, with no qualifier and nothing after it.
pub(in crate::analysis::classify) fn bare_call_head(initializer: &ast::Expr) -> Option<String> {
    let ast::Expr::CallExpr(call) = initializer else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.path()?;
    if path.qualifier().is_some() || path.coloncolon_token().is_some() {
        return None;
    }
    let segment = path.segment()?;
    let name = segment.name_ref()?;
    Some(name.text().to_string())
}
