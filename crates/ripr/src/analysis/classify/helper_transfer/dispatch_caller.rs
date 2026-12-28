//! Callers the helper chain does not bind (#20999, RIPR-SPEC-0108).
//!
//! The chain climbs through one caller whose call it can type: a direct
//! call, `self.`, or a value constructed at the call. A changed method that
//! `impl FromStr for D { fn from_str }` calls on a local (`let d = D { .. };
//! d.is_valid()`), or that two trait methods call, has no chain, so nothing
//! above it was read and reach looked ruled out.
//!
//! This reader only names such callers. It answers whether `caller` is
//! established to call `owner`, never which test enters the caller, so its
//! one consumer may move reach from ruled out to undecided and nothing else.

use super::*;
use crate::analysis::facts::TestFact;

/// The production functions other than `owner` that are established to call
/// it: a call site the chain itself would bind ([`call_sites`]), a call
/// spelled through the owner's type (`D::is_valid(&d)`, or `Self::` inside an
/// impl of that type), or `value.owner(..)` on a receiver the caller's own
/// body types as the owner's impl type, or returns as one. A name that is not unique in the
/// production index, and a receiver of another or an unknown type, name no
/// caller.
pub(in crate::analysis::classify) fn established_callers<'a>(
    owner: &FunctionSummary,
    index: &'a RustIndex,
) -> Vec<&'a FunctionSummary> {
    if production_chain_callee(&owner.name, index).is_none_or(|only| only.id != owner.id) {
        return Vec::new();
    }
    direct_callers(&owner.name, Some(&owner.id), index)
        .into_iter()
        .filter(|caller| {
            !caller.source_role.is_evidence_role()
                && (call_sites(caller, &owner.name, index).is_some()
                    || calls_through_typed_value(caller, owner, index)
                    || calls_on_the_returned_local(caller, owner, index))
        })
        .collect()
}

fn calls_through_typed_value(
    caller: &FunctionSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    let Some(owner_type) = impl_self_type(owner) else {
        return false;
    };
    let same_type = impl_self_type(caller).as_deref() == Some(owner_type.as_str());
    let as_test_fact = TestFact {
        name: caller.name.clone(),
        file: caller.file.clone(),
        start_line: caller.start_line,
        end_line: caller.end_line,
        body: caller.body.clone(),
        calls: caller.calls.clone(),
        assertions: Vec::new(),
        literals: caller.literals.clone(),
        attrs: caller.attrs.clone(),
        nested_fn_names: caller.nested_fn_names.clone(),
        let_bindings: caller.let_bindings.clone(),
        generated: None,
    };
    let syntax = super::super::owner_pin::OwnerPinSyntax::default();
    caller
        .calls
        .iter()
        .filter(|call| call.name == owner.name)
        .any(|call| {
            let masked = crate::analysis::extract::mask_comments_and_strings(&call.text);
            (same_type && !ufcs_call_offsets(&masked, "Self", &owner.name).is_empty())
                || receivers_are_typed_by(
                    index,
                    &as_test_fact,
                    owner,
                    &call.text,
                    &syntax,
                    true,
                    false,
                )
        })
}

/// httpdate's `from_str` binds `let date = parse(x).or_else(..)?;`, calls
/// `date.is_valid()` and returns `Ok(date)` as `Result<HttpDate, Error>`. No
/// binding spells the type, but the return type fixes it: the tail returns the
/// one local of that name, so the receiver is the owner's impl type.
fn calls_on_the_returned_local(
    caller: &FunctionSummary,
    owner: &FunctionSummary,
    index: &RustIndex,
) -> bool {
    use ra_ap_syntax::ast::{self, AstNode, HasArgList, HasGenericArgs, HasName};

    let named_type = |ty: ast::Type| match ty {
        ast::Type::PathType(path) => path.path()?.segment(),
        _ => None,
    };
    let returned_type = |declaration: &ast::Fn| {
        let segment = named_type(declaration.ret_type()?.ty()?)?;
        let name = segment.name_ref()?.text().to_string();
        if name != "Result" && name != "Option" {
            return Some((None, name));
        }
        let payload =
            segment
                .generic_arg_list()?
                .generic_args()
                .find_map(|argument| match argument {
                    ast::GenericArg::TypeArg(argument) => argument.ty(),
                    _ => None,
                })?;
        let constructor = if name == "Result" { "Ok" } else { "Some" };
        let payload = named_type(payload)?.name_ref()?.text().to_string();
        Some((Some(constructor), payload))
    };
    let returned_local = |body: &ast::BlockExpr, constructor: Option<&str>| {
        let tail = body.tail_expr()?;
        let local = match (constructor, tail) {
            (None, local) => local,
            (Some(constructor), ast::Expr::CallExpr(call)) => {
                if call.expr()?.syntax().text() != constructor {
                    return None;
                }
                call.arg_list()?.args().next()?
            }
            _ => return None,
        };
        match local {
            ast::Expr::PathExpr(path) => {
                Some(path.path()?.as_single_name_ref()?.text().to_string())
            }
            _ => None,
        }
    };
    let established = || {
        let owner_type = impl_self_type(owner)?;
        let declaration = super::super::transitive_reach::indexed_declaration(index, caller)?;
        let (constructor, returned) = returned_type(&declaration)?;
        let is_owner_type = returned == owner_type
            || (returned == "Self" && impl_self_type(caller).as_deref() == Some(&owner_type));
        let body = declaration.body()?;
        let local = returned_local(&body, constructor)?;
        // One binding of the name anywhere in the function, parameters and
        // closures included, so the receiver is the local the tail returns.
        let bindings = declaration
            .syntax()
            .descendants()
            .filter_map(ast::IdentPat::cast)
            .filter(|binding| binding.name().is_some_and(|name| name.text() == local))
            .count();
        let called = body
            .syntax()
            .descendants()
            .filter_map(ast::MethodCallExpr::cast)
            .any(|call| {
                call.name_ref()
                    .is_some_and(|name| name.text() == owner.name)
                    && call
                        .receiver()
                        .is_some_and(|receiver| receiver.syntax().text() == local.as_str())
            });
        Some(is_owner_type && bindings == 1 && called)
    };
    established().unwrap_or(false)
}
