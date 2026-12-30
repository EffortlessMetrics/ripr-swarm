//! A receiver built by `Ty::ctor(..).unwrap()`, `.expect(..)` or `?`.
//!
//! The type comes from the constructor's declared return type, `Option<Self>`
//! or `Result<Self, _>`, never from its spelling. Everything unread refuses.

use super::super::owner_pin::{file_renames_to, whole_word_offsets};
use super::{
    FunctionContainer, RustIndex, base_type_name, declared_return_type, impl_trait_name_from_path,
};
use crate::analysis::extract::mask_comments_and_strings;
use ra_ap_syntax::{
    AstNode, SyntaxNode, ast,
    ast::{HasArgList, HasGenericArgs, HasName},
};

/// Travels through the shared `factory` probe as a prefix of its type
/// argument, the way `ANNOTATION_REQUEST` does. A type spelling never starts
/// with `(`.
pub(super) const REQUEST_PREFIX: &str = "(unwrapped ";

/// `(Ty, ctor)`, or `(krate::Ty, ctor)`, when `expression` is `Ty::ctor(..)`
/// or `krate::Ty::ctor(..)` followed by exactly one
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
    let krate = match qualifier.qualifier() {
        None => None,
        Some(krate) if krate.qualifier().is_none() => {
            let segment = krate.segment()?;
            if krate.syntax().text() != segment.name_ref()?.syntax().text() {
                return None;
            }
            Some(segment.name_ref()?.text().to_string())
        }
        Some(_) => return None,
    };
    if name.generic_arg_list().is_some() || ty.generic_arg_list().is_some() {
        return None;
    }
    let ty = ty.name_ref()?.text().to_string();
    Some((
        krate.map_or(ty.clone(), |krate| format!("{krate}::{ty}")),
        name.name_ref()?.text().to_string(),
    ))
}

/// Whether `ty` declares exactly one inherent associated fn `name` whose
/// return type is `Option<Self>` or `Result<Self, _>` of the standard library,
/// and `ty::name` can name no other function.
pub(super) fn returns_wrapped_own_type(index: &RustIndex, ty: &str, name: &str) -> bool {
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
        || !names_one_type(index, ty, name)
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
        None => bare_wrapper_is_standard(index, &wrapper),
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

/// Whether `ty::name` can only be the one inherent constructor: the
/// workspace declares one type named `ty`, nothing aliases or renames a type
/// to `ty`, and no trait supplies an associated fn `name` (a trait's `name`
/// answers the path wherever the inherent one is not visible to the test).
fn names_one_type(index: &RustIndex, ty: &str, name: &str) -> bool {
    super::super::owner_pin::workspace_type_name_count(ty, index) == 1
        && !super::super::owner_pin::workspace_type_alias_declared(ty, index)
        && !index.functions().iter().any(|function| {
            function.name == name
                && match &function.item.container {
                    // `From::from` returns the bare type, which does not
                    // unwrap.
                    FunctionContainer::TraitImpl { trait_path, .. } => {
                        impl_trait_name_from_path(trait_path) != "From"
                    }
                    FunctionContainer::Trait { .. } | FunctionContainer::Unknown => true,
                    _ => false,
                }
        })
}

/// Whether a bare `Option`/`Result` keeps the standard meaning of its first
/// type argument everywhere in the workspace: no file renames anything to it,
/// none declares a struct, enum or union of that name, and every `type` item
/// of that name is a parsed alias passing its first parameter to `std`'s or
/// `core`'s type. A declaration written inside a macro is text the parser
/// never sees as an item, so the textual and parsed counts must agree.
fn bare_wrapper_is_standard(index: &RustIndex, wrapper: &str) -> bool {
    index
        .call_identity_memos
        .memo_flag(format!("standard_wrapper:{wrapper}"), || {
            index.files().iter().all(|(path, facts)| {
                if !facts.source.contains(wrapper) {
                    return true;
                }
                if file_renames_to(&facts.source, wrapper) {
                    return false;
                }
                let masked = mask_comments_and_strings(&facts.source);
                if ["struct", "enum", "union"]
                    .iter()
                    .any(|keyword| textual_declarations(&masked, keyword, wrapper) > 0)
                {
                    return false;
                }
                let aliases = textual_declarations(&masked, "type", wrapper);
                aliases == 0
                    || index
                        .source_syntax
                        .get(index, path)
                        .and_then(|snapshot| snapshot.tree())
                        .is_some_and(|tree| {
                            parsed_alias_count(tree.syntax(), wrapper) == aliases
                                && declarations_pass_through(tree.syntax(), wrapper)
                        })
            })
        })
}

/// How often `masked` (comments and strings blanked) writes `keyword name`,
/// inside macros included.
fn textual_declarations(masked: &str, keyword: &str, name: &str) -> usize {
    whole_word_offsets(masked, keyword)
        .into_iter()
        .filter(|offset| {
            let before = masked.get(..*offset).unwrap_or("");
            let rest = masked
                .get(offset + keyword.len()..)
                .unwrap_or("")
                .trim_start();
            let rest = rest.strip_prefix("r#").unwrap_or(rest);
            !before.ends_with("r#")
                && rest.strip_prefix(name).is_some_and(|after| {
                    !after
                        .chars()
                        .next()
                        .is_some_and(|ch| ch.is_alphanumeric() || ch == '_')
                })
        })
        .count()
}

fn parsed_alias_count(root: &SyntaxNode, wrapper: &str) -> usize {
    root.descendants()
        .filter_map(ast::TypeAlias::cast)
        .filter(|alias| alias.name().is_some_and(|name| name.text() == wrapper))
        .count()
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
