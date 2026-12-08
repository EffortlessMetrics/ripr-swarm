//! #17327: a shared name is not an observation of a value the test dropped.
//!
//! A `return_value` probe is confirmed when an exact assertion shares an
//! identifier token with the changed expression (RIPR-SPEC-0094). For
//! `self.major >= 1 && self.pre.is_empty()` that token can name an input of
//! the owner rather than its result: a test that calls `v.is_stable()`,
//! discards the value with `let _ = ..`, and asserts `assert_eq!(v.major, 1)`
//! reads the receiver's field, which no version of `is_stable` changes. A
//! local the test happens to call `major` is the same coincidence.
//!
//! When the test calls the owner itself, the call's value is in the test's
//! hands, so an assertion can observe the changed return only through that
//! call or a local that may hold its value. An assertion whose compared
//! operands name neither keeps its oracle strength but no longer confirms
//! observation through the shared name, so the finding reads
//! `weakly_exposed` instead of `exposed`.
//!
//! The rule only withdraws credit where no data connection is visible, and
//! reads every connection generously:
//! - a local counts when any `let` initializer or later assignment that
//!   feeds it mentions an owner call, directly or through another such local
//!   (`locals_that_may_hold_owner_value`);
//! - a local counts when a call stores into it: the root of a method call's
//!   receiver or of a `&mut` argument, when another argument of that call
//!   names an owner call or such a local (`seen.push(v.is_stable())`,
//!   `record(&mut r, v.is_stable())`);
//! - a name a parameter, `for`, closure, `if let` or `match` pattern binds
//!   counts, because those bindings are not followed;
//! - a body the parser cannot read keeps today's reading.
//!
//! Whether a connected operand actually carries the value (masking,
//! discarding inside the assertion) stays with `owner_value_sink`, which the
//! predicate family uses (#14206). Scope: only `return_value` probes, and only
//! tests related by a direct owner call whose body spells a call of the
//! owner. A test that reaches the owner through a helper, an operator or a
//! trait method it never names keeps today's token reading, since an
//! assertion on what the helper returns may carry the owner's value.
//!
//! Static evidence only: a connection says the syntax may carry the value,
//! not that the test would fail.

use super::super::rust_index::TestSummary;
use super::owner_value_sink::locals_that_may_hold_owner_value;
use crate::analysis::extract::{assertion_oracle_text, mask_comments_and_strings};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use crate::domain::{ProbeFamily, RelationReason};
use ra_ap_syntax::{AstNode, ast, ast::HasArgList};
use std::collections::BTreeSet;

/// Whether a token match from `assertion_text` must be withdrawn because the
/// assertion has no visible connection to the owner call `test` makes
/// itself.
pub(super) fn token_match_misses_owner_value(
    family: &ProbeFamily,
    reason: RelationReason,
    test: &TestSummary,
    assertion_text: &str,
    owner: Option<&str>,
) -> bool {
    if !matches!(family, ProbeFamily::ReturnValue) || reason != RelationReason::DirectOwnerCall {
        return false;
    }
    let Some(owner) = owner.filter(|owner| !owner.is_empty()) else {
        return false;
    };
    let body = mask_comments_and_strings(&test.body);
    if !spells_owner_call(&body, owner) {
        return false;
    }
    let Some(operands) = assertion_oracle_text(assertion_text) else {
        return false;
    };
    let operands = mask_comments_and_strings(&operands);
    if identifiers(&operands).any(|word| word == owner) {
        return false;
    }
    let Some(mut holders) = locals_that_may_hold_owner_value(test, owner) else {
        return false;
    };
    add_call_argument_holders(&test.body, owner, &mut holders);
    !identifiers(&operands).any(|word| holders.contains(word))
}

/// Adds the locals a call may store an owner value into: the root of a
/// method call's receiver (`seen.push(v.is_stable())`,
/// `r.set_major(v.is_stable())`) and the root of every `&mut` argument
/// (`record(&mut r, v.is_stable())`), when an argument of that call names an
/// owner call or a known holder. Repeats until nothing new is added.
fn add_call_argument_holders(body: &str, owner: &str, holders: &mut BTreeSet<String>) {
    let Some(parse) = parse_clean_source_file_memoized(body)
        .or_else(|| parse_clean_source_file_memoized(&format!("fn ripr_body() {{\n{body}\n}}")))
    else {
        return;
    };
    let root = parse.tree();
    let calls: Vec<(Option<ast::Expr>, Vec<ast::Expr>)> = root
        .syntax()
        .descendants()
        .filter_map(|node| {
            if let Some(call) = ast::MethodCallExpr::cast(node.clone()) {
                let args = call.arg_list()?.args().collect();
                return Some((call.receiver(), args));
            }
            let call = ast::CallExpr::cast(node)?;
            Some((None, call.arg_list()?.args().collect()))
        })
        .collect();
    loop {
        let before = holders.len();
        for (receiver, args) in &calls {
            let feeds = args.iter().any(|arg| {
                let text = mask_comments_and_strings(&arg.syntax().text().to_string());
                spells_owner_call(&text, owner)
                    || identifiers(&text).any(|word| holders.contains(word))
            });
            if !feeds {
                continue;
            }
            if let Some(name) = receiver.as_ref().and_then(root_local) {
                holders.insert(name);
            }
            for arg in args {
                if let ast::Expr::RefExpr(reference) = arg
                    && reference.mut_token().is_some()
                    && let Some(name) = reference.expr().as_ref().and_then(root_local)
                {
                    holders.insert(name);
                }
            }
        }
        if holders.len() == before {
            return;
        }
    }
}

/// The local a place expression starts from: `r` for `r`, `r.pre`,
/// `r.items[0]` or `r.inner().log`.
fn root_local(expr: &ast::Expr) -> Option<String> {
    let mut expr = expr.clone();
    loop {
        expr = match expr {
            ast::Expr::FieldExpr(field) => field.expr()?,
            ast::Expr::IndexExpr(index) => index.base()?,
            ast::Expr::MethodCallExpr(call) => call.receiver()?,
            ast::Expr::ParenExpr(paren) => paren.expr()?,
            ast::Expr::PrefixExpr(prefix) => prefix.expr()?,
            ast::Expr::RefExpr(reference) => reference.expr()?,
            ast::Expr::PathExpr(path) => {
                let path = path.path().filter(|path| path.qualifier().is_none())?;
                let name = path.segment()?.name_ref()?;
                return Some(name.text().to_string());
            }
            _ => return None,
        };
    }
}

fn is_ident(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

/// The identifier words of `text`. A raw identifier's `r#` prefix is split
/// off by the separator, leaving the bare name.
fn identifiers(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| !is_ident(ch))
        .filter(|word| !word.is_empty())
}

/// Whether masked `body` holds `owner(`, `.owner(` or `owner::<..>(` as a
/// whole word.
fn spells_owner_call(body: &str, owner: &str) -> bool {
    body.match_indices(owner).any(|(start, _)| {
        let before_ok = body[..start]
            .chars()
            .next_back()
            .is_none_or(|ch| !is_ident(ch));
        let after = &body[start + owner.len()..];
        let after_ok = !after.starts_with(is_ident);
        let after = after.trim_start();
        before_ok && after_ok && (after.starts_with('(') || after.starts_with("::<"))
    })
}
