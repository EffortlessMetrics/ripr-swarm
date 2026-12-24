//! A receiver built by `Ty::ctor(..).unwrap()`, `.expect(..)` or `?`.
//!
//! The type comes from the constructor's declared return type, `Option<Self>`
//! or `Result<Self, _>`, never from its spelling. Everything unread refuses.

use super::super::owner_pin::file_renames_to;
use super::{
    FunctionContainer, FunctionSummary, RustIndex, base_type_name, declared_return_type,
    impl_trait_name_from_path,
};
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasArgList, HasGenericArgs, HasName},
};
use std::path::Path;

/// Travels through the shared `factory` probe as a prefix of its type
/// argument, the way `ANNOTATION_REQUEST` does. A type spelling never starts
/// with `(`.
pub(super) const REQUEST_PREFIX: &str = "(unwrapped ";

/// `(Ty, ctor)` when `expression` is `Ty::ctor(..)` followed by exactly one
/// `.unwrap()`, `.expect(..)` or `?`.
pub(super) fn unwrapped_constructor_call(expression: &ast::Expr) -> Option<(String, String)> {
    let inner = match expression {
        ast::Expr::TryExpr(tried) => tried.expr()?,
        ast::Expr::MethodCallExpr(call) => {
            let arguments = call.arg_list()?.args().count();
            match (call.name_ref()?.text().to_string().as_str(), arguments) {
                ("unwrap", 0) | ("expect", 1) if call.generic_arg_list().is_none() => {
                    call.receiver()?
                }
                _ => return None,
            }
        }
        _ => return None,
    };
    let ast::Expr::CallExpr(call) = inner else {
        return None;
    };
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.path()?;
    let name = path.segment()?;
    let qualifier = path.qualifier()?;
    let ty = qualifier.segment()?;
    if qualifier.qualifier().is_some()
        || name.generic_arg_list().is_some()
        || ty.generic_arg_list().is_some()
    {
        return None;
    }
    Some((
        ty.name_ref()?.text().to_string(),
        name.name_ref()?.text().to_string(),
    ))
}

/// Whether `name` is assigned again after `binding` and before `call`.
pub(super) fn reassigned_between(
    list: &SyntaxNode,
    binding: &SyntaxNode,
    call: &SyntaxNode,
    name: &str,
) -> bool {
    list.descendants()
        .filter_map(ast::BinExpr::cast)
        .filter(|assignment| {
            let start = assignment.syntax().text_range().start();
            start >= binding.text_range().end() && start < call.text_range().start()
        })
        .any(|assignment| {
            matches!(
                assignment.op_kind(),
                Some(ast::BinaryOp::Assignment { op: None })
            ) && assignment
                .lhs()
                .is_some_and(|lhs| lhs.syntax().text().to_string().trim() == name)
        })
}

/// Whether `ty` declares exactly one inherent associated fn `name` whose
/// return type is `Option<Self>` or `Result<Self, _>` of the standard library,
/// and `ty::name` can name no other function.
pub(super) fn returns_wrapped_own_type(
    index: &RustIndex,
    ty: &str,
    name: &str,
    owner: Option<&FunctionSummary>,
) -> bool {
    let mut declarations = index.functions().iter().filter(|function| {
        function.name == name
            && matches!(&function.item.container,
                FunctionContainer::Inherent { self_ty } if base_type_name(self_ty) == ty)
    });
    let (Some(function), None) = (declarations.next(), declarations.next()) else {
        return false;
    };
    if function.item.has_self_param
        || !super::super::owner_pin::inherent_factory_declaration_is_authoritative(
            function, ty, index,
        )
        || !names_one_type(index, ty, function, owner)
    {
        return false;
    }
    let Some(ast::Type::PathType(returned)) = declared_return_type(function, index, ty) else {
        return false;
    };
    let Some(path) = returned.path() else {
        return false;
    };
    let Some(segment) = path.segment() else {
        return false;
    };
    let Some(wrapper) = segment.name_ref().map(|name| name.text().to_string()) else {
        return false;
    };
    let module = match wrapper.as_str() {
        "Option" => "option",
        "Result" => "result",
        _ => return false,
    };
    let standard = match path.qualifier() {
        None => bare_wrapper_is_standard(index, &function.file, &wrapper),
        Some(qualifier) => {
            let qualifier: String = qualifier
                .syntax()
                .text()
                .to_string()
                .split_whitespace()
                .collect();
            let qualifier = qualifier.trim_start_matches("::");
            qualifier == format!("std::{module}") || qualifier == format!("core::{module}")
        }
    };
    if !standard {
        return false;
    }
    let Some(ast::GenericArg::TypeArg(success)) = segment
        .generic_arg_list()
        .and_then(|arguments| arguments.generic_args().next())
    else {
        return false;
    };
    let Some(success) = success.ty() else {
        return false;
    };
    let success = success.syntax().text().to_string();
    let success = base_type_name(success.trim());
    success == "Self" || success == ty
}

/// Whether `ty::constructor` builds the type the probed method belongs to.
/// One declaration of `ty` in the workspace settles it. With several (a test
/// helper `struct Version(..)` beside the library's), the constructor and the
/// method must sit in one file that declares `ty` once, nothing may alias or
/// rename a type to `ty`, and no trait may supply `name` to another of them.
fn names_one_type(
    index: &RustIndex,
    ty: &str,
    constructor: &FunctionSummary,
    owner: Option<&FunctionSummary>,
) -> bool {
    match super::super::owner_pin::workspace_type_name_count(ty, index) {
        0 => false,
        1 => true,
        _ => {
            owner.is_some_and(|owner| owner.file == constructor.file)
                && index.files().get(&constructor.file).is_some_and(|facts| {
                    super::super::owner_pin::source_type_declaration_count(&facts.source, ty) == 1
                })
                && !super::super::owner_pin::workspace_type_alias_declared(ty, index)
                && !index.functions().iter().any(|function| {
                    function.name == constructor.name
                        && match &function.item.container {
                            FunctionContainer::TraitImpl { trait_path, .. } => {
                                // `From::from` returns the bare type, which
                                // does not unwrap.
                                impl_trait_name_from_path(trait_path) != "From"
                            }
                            FunctionContainer::Trait { .. } | FunctionContainer::Unknown => true,
                            _ => false,
                        }
                })
        }
    }
}

/// Whether a bare `Option`/`Result` in `owner_file` keeps the standard
/// meaning of its first type argument: the file renames nothing to it, and
/// every workspace declaration of the name is an alias passing its first
/// parameter to `std`'s or `core`'s type.
fn bare_wrapper_is_standard(index: &RustIndex, owner_file: &Path, wrapper: &str) -> bool {
    let Some(facts) = index.files().get(owner_file) else {
        return false;
    };
    if file_renames_to(&facts.source, wrapper) {
        return false;
    }
    if super::super::owner_pin::workspace_type_name_count(wrapper, index) == 0 {
        return true;
    }
    index
        .call_identity_memos
        .memo_flag(format!("standard_wrapper:{wrapper}"), || {
            index.files().iter().all(|(path, facts)| {
                !facts.source.contains(wrapper)
                    || index
                        .source_syntax
                        .get(index, path)
                        .and_then(|snapshot| snapshot.tree())
                        .is_some_and(|tree| declarations_pass_through(tree.syntax(), wrapper))
            })
        })
}

fn declarations_pass_through(root: &SyntaxNode, wrapper: &str) -> bool {
    let named = |name: Option<ast::Name>| name.is_some_and(|name| name.text() == wrapper);
    root.descendants().all(|node| {
        if let Some(item) = ast::Struct::cast(node.clone()) {
            return !named(item.name());
        }
        if let Some(item) = ast::Enum::cast(node.clone()) {
            return !named(item.name());
        }
        if let Some(item) = ast::Union::cast(node.clone()) {
            return !named(item.name());
        }
        let Some(alias) = ast::TypeAlias::cast(node.clone()) else {
            return true;
        };
        // An associated `type Result;` is only reachable as `Self::Result`.
        if !named(alias.name()) || node.parent().and_then(ast::AssocItemList::cast).is_some() {
            return true;
        }
        alias_passes_through(&alias, wrapper)
    })
}

/// `type Result<T, ..> = std::result::Result<T, ..>`.
fn alias_passes_through(alias: &ast::TypeAlias, wrapper: &str) -> bool {
    let compact =
        |node: &SyntaxNode| -> String { node.text().to_string().split_whitespace().collect() };
    let Some(parameter) = ast::HasGenericParams::generic_param_list(alias)
        .and_then(|parameters| parameters.generic_params().next())
        .and_then(|parameter| match parameter {
            ast::GenericParam::TypeParam(parameter) => parameter.name(),
            _ => None,
        })
    else {
        return false;
    };
    let Some(aliased) = alias.ty() else {
        return false;
    };
    let aliased = compact(aliased.syntax());
    let aliased = aliased.trim_start_matches("::");
    let module = wrapper.to_ascii_lowercase();
    ["std", "core"].iter().any(|root| {
        aliased
            .strip_prefix(&format!("{root}::{module}::{wrapper}<{parameter}"))
            .is_some_and(|rest| rest.starts_with([',', '>']))
    })
}
