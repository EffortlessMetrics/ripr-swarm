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
use crate::analysis::facts::{
    CallFact, FunctionContainer, FunctionSourceRole, FunctionSummary, RustIndex,
};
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
    if candidates.next().is_some() {
        return None;
    }
    let mut mentions = caller.calls.iter().filter(|call| call.name == callee_name);
    let call = mentions.next()?;
    if mentions.next().is_some() {
        return None;
    }
    qualified_hop_to(caller, callee, call, index)
}

/// The hop of [`qualified_free_hop`] once its caller has decided which
/// function the name means and which call spells it: `callee` is a
/// module-level `fn`, and `call` in `caller` spells its module path to it.
fn qualified_hop_to(
    caller: &FunctionSummary,
    callee: &FunctionSummary,
    call: &CallFact,
    index: &RustIndex,
) -> Option<HelperHop> {
    let callee_name = callee.name.as_str();
    if callee.item.container != FunctionContainer::Free
        || !callee.item.has_body
        || !in_own_library(index, caller)
        || !in_own_library(index, callee)
        || related_tests::package_prefix(&caller.file)
            != related_tests::package_prefix(&callee.file)
    {
        return None;
    }
    let caller_module = call_identity::root_library_member_module_path(index, caller)?;
    let callee_module = call_identity::root_library_item_module_path(index, callee)?;

    let masked = crate::analysis::language::mask_rust_comments_and_strings(&call.text);
    let (qualifier, paren) = sole_qualified_call(&masked, callee_name)?;
    // A call token inside a macro need not execute, and its arguments may
    // introduce bindings the ordinary syntax tree cannot resolve.
    if super::caller_invokes_opaque_macro(&caller.body, true) {
        return None;
    }
    let source = index.files().get(&caller.file)?.source.to_string();
    let resolved = resolve_qualifier(&qualifier, &caller_module, &source)?;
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

/// Whether `text` is the declaration line `fn name(..` and nothing else that
/// names `name`: the call scan records it as a call of `name`, and it is not
/// one. A one-line body that also calls `name` mentions it twice.
fn is_own_header(text: &str, name: &str) -> bool {
    let masked = crate::analysis::language::mask_rust_comments_and_strings(text);
    masked.match_indices(name).count() == 1
        && masked
            .split_once(name)
            .is_some_and(|(head, _)| head.split_whitespace().next_back() == Some("fn"))
}

/// The chain of a changed free function whose one public entry is an
/// inherent method of the same name (#5330): `VersionReq::min_version(&self)`
/// is `eval::min_version(self)`. The name-keyed chain stops there because the
/// name is not unique, but the two cannot be confused at either end: the
/// method spells the free function's module path, and a method call
/// (`req.min_version()`) can never run a free function.
///
/// Fail closed, all of:
///
/// - `owner` is a module-level `fn` of a library, private to its crate;
/// - every other function of its name is an inherent method taking `self`, or
///   lives in a plain integration-test file (another crate, which cannot name
///   the private owner);
/// - exactly one production function calls the name other than by method
///   syntax (a declaration of the name is not a call), and it is one of those
///   methods;
/// - that method hands out the call's value whenever it gets to the call
///   ([`delegation_call`]), and the call resolves to the owner by
///   [`qualified_free_hop`]'s rules.
///
/// The `bool` is [`Delegation::may_not_run`] (#23461).
///
/// The chain has that one hop. It is not climbed by name: a test reaches the
/// method only by a receiver call whose receiver is typed as the impl type.
pub(in crate::analysis) fn namesake_method_delegation(
    owner: &FunctionSummary,
    index: &RustIndex,
) -> Option<(HelperHop, bool)> {
    if owner.item.container != FunctionContainer::Free
        || owner.source_role != FunctionSourceRole::Production
        || !call_identity::owner_is_private_to_its_crate(index, owner)
    {
        return None;
    }
    let functions = index.functions();
    let mut methods = Vec::new();
    for function in functions.iter() {
        if function.name.trim_start_matches("r#") != owner.name.trim_start_matches("r#")
            || (function.file == owner.file && function.start_line == owner.start_line)
            || call_identity::is_plain_integration_test_file(index, &function.file)
        {
            continue;
        }
        if !matches!(function.item.container, FunctionContainer::Inherent { .. })
            || !function.item.has_self_param
        {
            return None;
        }
        methods.push((function.file.clone(), function.start_line));
    }
    if methods.is_empty() {
        return None;
    }
    let mut callers = super::direct_callers(&owner.name, Some(&owner.id), index)
        .into_iter()
        .filter(|caller| {
            !caller.source_role.is_evidence_role()
                && !call_identity::is_plain_integration_test_file(index, &caller.file)
                && caller
                    .calls
                    .iter()
                    .filter(|call| {
                        call.name == owner.name
                            && !(caller.name == owner.name
                                && is_own_header(&call.text, &owner.name))
                    })
                    .any(|call| !super::mentions_only_as_receiver_call(&call.text, &owner.name))
        });
    let caller = callers.next()?;
    if callers.next().is_some() || !methods.contains(&(caller.file.clone(), caller.start_line)) {
        return None;
    }
    // The call is read from the syntax, so the method's layout and its own
    // header line say nothing about it.
    let delegation = delegation_call(&caller.body, &owner.name)?;
    let call = CallFact {
        line: caller.start_line,
        name: owner.name.clone(),
        text: delegation.call.into(),
    };
    Some((
        qualified_hop_to(caller, owner, &call, index)?,
        delegation.may_not_run,
    ))
}

/// The delegating call [`delegation_call`] read in a method.
struct Delegation {
    call: String,
    /// A `?` or `return` of the method can leave it before the call is made:
    /// in an earlier statement, or in the call's own arguments (#23032). The
    /// function runs for the inputs that do not take that exit, so the edge
    /// is kept, but reach through it is not established (#23461).
    may_not_run: bool,
}

/// The text of the path call of `name` in the method `body`, when it is the
/// only mention of `name` besides the method's own and the method hands out
/// its value: the call, or a method chain or `?` on it, is the body's tail
/// expression or a `return` statement of the body itself. A `?` or `return`
/// that can leave the method before the call, earlier in the body or in the
/// call's own arguments, sets [`Delegation::may_not_run`]. A call under a
/// branch, loop, closure, block or macro, one after a macro or after a `?` or
/// `return` inside a closure or nested body, and a body holding any attribute
/// answer `None`.
fn delegation_call(body: &str, name: &str) -> Option<Delegation> {
    use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasArgList, ast::HasName};
    let parse = crate::analysis::syntax::parse_clean_source_file(body)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let statements = function.body()?.stmt_list()?;
    if statements
        .syntax()
        .descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let own_name = function.name()?.syntax().text_range();
    let mut mentions = function
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| {
            token.kind() == SyntaxKind::IDENT
                && token.text().trim_start_matches("r#") == name.trim_start_matches("r#")
                && !own_name.contains_range(token.text_range())
        });
    let mention = mentions.next()?;
    if mentions.next().is_some() {
        return None;
    }
    let path = mention.parent_ancestors().find_map(ast::Path::cast)?;
    let path_expr = ast::PathExpr::cast(path.syntax().parent()?)?;
    let call = ast::CallExpr::cast(path_expr.syntax().parent()?)?;
    if call.expr()?.syntax() != path_expr.syntax() {
        return None;
    }
    let mut value = ast::Expr::CallExpr(call.clone());
    while let Some(parent) = value.syntax().parent().and_then(ast::Expr::cast) {
        let carries = match &parent {
            ast::Expr::MethodCallExpr(method) => method
                .receiver()
                .is_some_and(|receiver| receiver.syntax() == value.syntax()),
            ast::Expr::TryExpr(_) | ast::Expr::ParenExpr(_) | ast::Expr::ReturnExpr(_) => true,
            _ => false,
        };
        if !carries {
            return None;
        }
        value = parent;
    }
    let returns = matches!(value, ast::Expr::ReturnExpr(_));
    let is_tail = statements
        .tail_expr()
        .is_some_and(|tail| tail.syntax() == value.syntax());
    let holder = value.syntax().parent()?;
    let own_statement = ast::ExprStmt::can_cast(holder.kind())
        && holder.parent().as_ref() == Some(statements.syntax());
    if !(is_tail || (returns && own_statement)) {
        return None;
    }
    // A macro before it (`todo!()`, `panic!`) can end every run.
    let start = value.syntax().text_range().start();
    let mut may_not_run = false;
    for node in statements.syntax().descendants() {
        if node.text_range().end() > start {
            continue;
        }
        if ast::MacroCall::can_cast(node.kind()) {
            return None;
        }
        if ast::ReturnExpr::can_cast(node.kind()) || ast::TryExpr::can_cast(node.kind()) {
            if !leaves_the_method(&node, statements.syntax()) {
                return None;
            }
            // A `return` that is a statement of the body itself ends every
            // run: the call after it is dead code, not one that may run.
            if ast::ReturnExpr::can_cast(node.kind())
                && node.parent().is_some_and(|holder| {
                    ast::ExprStmt::can_cast(holder.kind())
                        && holder.parent().as_ref() == Some(statements.syntax())
                })
            {
                return None;
            }
            may_not_run = true;
        }
    }
    // So does an argument that is itself a `return` (`f(return None)`).
    if call.arg_list().is_some_and(|arguments| {
        arguments
            .args()
            .any(|arg| matches!(arg, ast::Expr::ReturnExpr(_)))
    }) {
        return None;
    }
    // An argument that leaves the method first (`f(self.guard()?)`, a
    // `return` in an `if` argument) means the callee may not run (#23032).
    // A `break` or `continue` can only target a loop inside the argument,
    // since the call is not under one.
    may_not_run |= call.arg_list().is_some_and(|arguments| {
        arguments.syntax().descendants().any(|node| {
            (ast::ReturnExpr::can_cast(node.kind()) || ast::TryExpr::can_cast(node.kind()))
                && leaves_the_method(&node, arguments.syntax())
        })
    });
    Some(Delegation {
        call: call.syntax().text().to_string(),
        may_not_run,
    })
}

/// Whether the `?` or `return` at `node`, inside `within`, leaves the method:
/// one in a closure, nested `fn` or `async` block leaves only that body.
fn leaves_the_method(node: &ra_ap_syntax::SyntaxNode, within: &ra_ap_syntax::SyntaxNode) -> bool {
    use ra_ap_syntax::{AstNode, ast};
    !node
        .ancestors()
        .take_while(|ancestor| ancestor != within)
        .any(|ancestor| {
            ast::ClosureExpr::can_cast(ancestor.kind())
                || ast::Fn::can_cast(ancestor.kind())
                || ast::BlockExpr::cast(ancestor).is_some_and(|block| block.async_token().is_some())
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
            if first.starts_with("r#") || namespace_may_rebind(caller_source, first) {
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
pub(super) fn namespace_may_rebind(source: &str, name: &str) -> bool {
    use ra_ap_syntax::{AstNode, SyntaxKind, ast, ast::HasName};
    if call_identity::source_may_splice_items(source, true) {
        return true;
    }
    let Some(parse) = crate::analysis::syntax::parse_clean_source_file(source) else {
        return true;
    };
    parse.tree().syntax().descendants().any(|item| {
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

#[cfg(test)]
mod tests;
