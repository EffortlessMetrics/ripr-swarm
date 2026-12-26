//! A hop whose call is spelled through an own-crate module path (#8999).
//!
//! `VersionReq::matches` calls `eval::matches_req(..)`: the call is a path
//! qualified invocation, and name identity alone is not callee identity
//! (#3296 review B1). The hop binds here only when the spelled path resolves,
//! from the caller's own module, to the module the unique free-function
//! callee is defined in. Every other shape declines and keeps the
//! pre-existing "not statically splittable" stop.
//!
//! Fail-closed admit, all of:
//!
//! - the callee is the one function of its name, a module-level `fn` with a
//!   body, and caller and callee are items of the same package's library
//!   (both compose under that package's `src/lib.rs` — the root package's or
//!   a workspace member's, #20001 — no `#[path]` remap, every module
//!   segment declared exactly once in that package);
//! - the caller mentions the callee name exactly once in one call fact, as
//!   `<qualifier>::<callee>(..)` with a plain-identifier qualifier;
//! - the qualifier is `crate::..`, `self::..`, `super::..` or a child module
//!   of the caller's module, and no import, alias, generic parameter or
//!   local declaration may rebind a bare first segment;
//! - the resolved module path equals the callee's module path.
//!
//! A caller whose whole tail is exactly that qualified call (`pub fn
//! is_big(v: u32) -> bool { eval::big(v) }`) forwards the callee's result like
//! a bare-name direct hop (#5330, `own_module_qualifier`); any other tail
//! keeps the hop reach-only for propagation.

use super::HelperHop;
use crate::analysis::classify::{call_identity, related_tests};
use crate::analysis::facts::{FunctionContainer, FunctionSummary, RustIndex};
use std::collections::BTreeSet;

pub(super) fn qualified_free_hop(
    caller: &FunctionSummary,
    callee_name: &str,
    index: &RustIndex,
) -> Option<HelperHop> {
    let mut candidates = index
        .functions()
        .iter()
        .filter(|function| function.name == callee_name);
    let callee = candidates.next()?;
    if candidates.next().is_some()
        || callee.item.container != FunctionContainer::Free
        || !callee.item.has_body
    {
        return None;
    }
    if !in_own_library(index, caller)
        || !in_own_library(index, callee)
        || related_tests::package_prefix(&caller.file)
            != related_tests::package_prefix(&callee.file)
    {
        return None;
    }
    let caller_module = call_identity::root_library_member_module_path(index, caller)?;
    let callee_module = call_identity::root_library_item_module_path(index, callee)?;

    let mut mentions = caller.calls.iter().filter(|call| call.name == callee_name);
    let call = mentions.next()?;
    if mentions.next().is_some() {
        return None;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&call.text);
    let (qualifier, paren) = sole_qualified_call(&masked, callee_name)?;
    // A call token inside a macro need not execute, and its arguments may
    // introduce bindings the ordinary syntax tree cannot resolve.
    if super::caller_invokes_opaque_macro(&caller.body, true) {
        return None;
    }
    let source = index.files().get(&caller.file)?.source.to_string();
    let resolved = resolve_qualifier(&qualifier, &caller_module, &source, caller.start_line)?;
    if resolved != callee_module {
        return None;
    }
    let arguments = super::call_arguments(caller, call, paren)?;
    Some(HelperHop {
        caller: caller.clone(),
        call_text: call.text.to_string(),
        arguments,
        receiver: None,
        through_macro: false,
        multi_site: false,
        module_qualified: true,
        crate_qualifier: None,
        transparent_macros_rebound: super::transparent_macro_name_rebound(&caller.body, index),
        verified_macro_roots: super::audited_macro_roots::verified_macro_roots(caller, index),
        diverging_handlers: Vec::new(),
    })
}

/// The qualifier this route resolved for `hop`, spelled as the caller wrote
/// it (`eval`, `crate::eval`, `self::eval`), or `None` when `hop` did not come
/// from this route. Read again from the recorded call text rather than kept
/// on the hop, so no other `HelperHop` literal has to carry it (#5330).
///
/// Two routes build a module-qualified hop with no crate qualifier: this one,
/// whose caller is an item of its package's library, and the #8387
/// integration-test helper hop, whose caller lives under `tests/` and stays
/// reach only. The caller's file tells them apart.
pub(super) fn own_module_qualifier(hop: &HelperHop, callee: &str) -> Option<String> {
    if !hop.module_qualified
        || hop.crate_qualifier.is_some()
        || hop.receiver.is_some()
        || hop.reach_only()
        || call_identity::under_tests_dir(&hop.caller.file)
    {
        return None;
    }
    let masked = crate::analysis::language::mask_rust_comments_and_strings(&hop.call_text);
    let (qualifier, _) = sole_qualified_call(&masked, callee)?;
    Some(qualifier.join("::"))
}

/// Whether `function` is an item of its own package's library: a `src/`
/// file of that package composing under its `src/lib.rs` (`src/lib.rs` for
/// the root package, `<member>/src/lib.rs` for a workspace member, #20001).
fn in_own_library(index: &RustIndex, function: &FunctionSummary) -> bool {
    !related_tests::path_is_absolute_form(&function.file)
        && !call_identity::under_tests_dir(&function.file)
        && super::super::owner_pin::target_root(&function.file, index, &BTreeSet::new())
            .is_some_and(|root| {
                root == call_identity::library_root_path(
                    related_tests::package_prefix(&function.file).as_deref(),
                )
            })
}

/// The qualifier segments and the byte index of the argument-list paren of
/// the only mention of `callee` in `masked`, when that mention is a path
/// qualified call (`a::b::callee(`). `None` for a bare, method, generic or
/// repeated mention.
pub(super) fn sole_qualified_call(masked: &str, callee: &str) -> Option<(Vec<String>, usize)> {
    let is_word = |ch: char| ch.is_alphanumeric() || ch == '_' || !ch.is_ascii();
    let mut found = None;
    for (at, _) in masked.match_indices(callee) {
        if masked[..at].chars().next_back().is_some_and(is_word)
            || masked[at + callee.len()..]
                .chars()
                .next()
                .is_some_and(is_word)
        {
            continue;
        }
        if found.is_some() {
            return None;
        }
        found = Some(at);
    }
    let at = found?;
    let after = &masked[at + callee.len()..];
    if !after.starts_with('(') {
        return None;
    }
    let paren = at + callee.len();
    let mut rest = &masked[..at];
    let mut segments = Vec::new();
    while let Some(head) = rest.strip_suffix("::") {
        let start = head
            .rfind(|ch: char| !is_word(ch))
            .map_or(0, |index| index + 1);
        let segment = &head[start..];
        if segment.is_empty()
            || !segment.is_ascii()
            || segment.starts_with(|ch: char| ch.is_ascii_digit())
        {
            return None;
        }
        segments.push(segment.to_string());
        rest = &head[..start];
    }
    // A leading `::`, a generic argument list or a receiver before the path
    // is not a plain own-crate module path.
    if segments.is_empty() || rest.ends_with([':', '.', '>', '<', '#']) {
        return None;
    }
    segments.reverse();
    Some((segments, paren))
}

/// The module path `qualifier` names when written in `caller_module`, or
/// `None` when it cannot be read (fails closed).
fn resolve_qualifier(
    qualifier: &[String],
    caller_module: &[String],
    caller_source: &str,
    caller_line: usize,
) -> Option<Vec<String>> {
    let mut segments = qualifier.iter().map(String::as_str).peekable();
    let mut base: Vec<String> = caller_module.to_vec();
    match segments.peek().copied()? {
        "crate" => {
            segments.next();
            base.clear();
        }
        "self" => {
            segments.next();
        }
        "super" => {
            while segments.peek() == Some(&"super") {
                segments.next();
                base.pop()?;
            }
        }
        first => {
            // A bare first segment names a child module of this module only
            // when no import may bind the name to something else.
            if first.starts_with("r#") || namespace_may_rebind(caller_source, first, caller_line) {
                return None;
            }
        }
    }
    for segment in segments {
        if matches!(segment, "crate" | "self" | "super") || segment.starts_with("r#") {
            return None;
        }
        base.push(segment.to_string());
    }
    Some(base)
}

/// Conservatively refuse imports, aliases, generic parameters and block-local
/// declarations that can give a bare module segment a different identity.
///
/// An item inside an inline module that does not hold the caller (at
/// `caller_line`) binds names only there, so the usual
/// `mod tests { use super::*; }` below the caller is not one. What the
/// caller's own module takes from such a module needs a `use` of its own,
/// which is read here.
pub(super) fn namespace_may_rebind(source: &str, name: &str, caller_line: usize) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasName};
    if call_identity::source_may_splice_items(source, true) {
        return true;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    let caller = line_range(source, caller_line);
    parse.tree().syntax().descendants().any(|item| {
        if (ast::Use::can_cast(item.kind())
            || ast::ExternCrate::can_cast(item.kind())
            || ast::AnyHasName::can_cast(item.kind()))
            && in_module_without(&item, &caller)
        {
            return false;
        }
        if ast::Use::can_cast(item.kind()) || ast::ExternCrate::can_cast(item.kind()) {
            return item.descendants_with_tokens().any(|element| {
                element.kind() == SyntaxKind::STAR
                    || element.kind() == SyntaxKind::IDENT
                        && element
                            .as_token()
                            .is_some_and(|token| token.text().trim_start_matches("r#") == name)
            });
        }
        if ast::Module::can_cast(item.kind())
            && !item
                .ancestors()
                .any(|node| ast::BlockExpr::can_cast(node.kind()))
        {
            return false;
        }
        ast::AnyHasName::cast(item)
            .and_then(|item| item.name())
            .is_some_and(|ident| {
                ident.syntax().descendants_with_tokens().any(|element| {
                    element.kind() == SyntaxKind::IDENT
                        && element
                            .as_token()
                            .is_some_and(|token| token.text().trim_start_matches("r#") == name)
                })
            })
    })
}

/// The bytes of the 1-based `line` with its line break. The range of a line
/// past the end starts and ends after the source.
fn line_range(source: &str, line: usize) -> std::ops::Range<usize> {
    let mut start = 0;
    for (at, text) in source.split_inclusive('\n').enumerate() {
        if at + 1 == line {
            return start..start + text.len();
        }
        start += text.len();
    }
    source.len() + 1..source.len() + 1
}

/// Whether an inline module around `item` ends before `line` or starts after
/// it. Offsets alone, since this runs for every name in the file.
fn in_module_without(item: &ra_ap_syntax::SyntaxNode, line: &std::ops::Range<usize>) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    item.ancestors()
        .skip(1)
        .filter(|node| ast::Module::can_cast(node.kind()))
        .any(|module| {
            let range = module.text_range();
            usize::from(range.start()) >= line.end || usize::from(range.end()) < line.start
        })
}

#[cfg(test)]
mod tests;
