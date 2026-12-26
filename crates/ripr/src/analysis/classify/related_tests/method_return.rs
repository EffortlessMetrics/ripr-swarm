//! #20824: what an inherent owner's receiver may be read from when another
//! method returns it (`let arg = raw.first();`).
//!
//! The declared return type names the receiver. Autoderef reaches an inherent
//! method through a borrow, so `-> &Arg` types it as `-> Arg` does, and
//! `.unwrap()` or `.expect(..)` takes the payload of a declared `Option` or
//! `Result`. The type is matched by name, so the name must mean the owner's
//! type where the returning method is written.

use super::{
    FunctionContainer, FunctionSummary, MethodReturnReading, MethodReturnReceiver, RustIndex,
    file_imports_name_from_external_crate,
};
use crate::analysis::classify::owner_pin::{
    workspace_type_alias_declared, workspace_type_name_count,
};
use crate::analysis::classify::reveal::contains_as_whole_word;
use ra_ap_syntax::ast::{self, HasArgList, HasGenericArgs};

/// Whether `name` declares exactly one workspace type and no alias.
pub(super) fn one_type_has_the_name(name: &str, index: &RustIndex) -> bool {
    workspace_type_name_count(name, index) == 1 && !workspace_type_alias_declared(name, index)
}

/// The call under a trailing `.unwrap()` or `.expect(..)`, and whether there
/// was one. Only a method call under it is read here.
pub(super) fn without_unwrap(
    initializer: &ast::MethodCallExpr,
    context: MethodReturnReceiver<'_>,
) -> (ast::MethodCallExpr, bool) {
    let arguments = initializer.arg_list().map_or(0, |list| list.args().count());
    let unwraps = context.reading == MethodReturnReading::Inherent
        && initializer
            .name_ref()
            .is_some_and(|name| match name.text().trim() {
                "unwrap" => arguments == 0,
                "expect" => arguments == 1,
                _ => false,
            });
    match initializer.receiver() {
        Some(ast::Expr::MethodCallExpr(inner)) if unwraps => (inner, true),
        _ => (initializer.clone(), false),
    }
}

/// The type a receiver holds when `selected` declares `returned`, or `None`
/// when the declaration does not say.
pub(super) fn receiver_type(
    returned: ast::Type,
    unwrapped: bool,
    impl_type: &str,
    selected: &FunctionSummary,
    context: MethodReturnReceiver<'_>,
) -> Option<ast::Type> {
    if context.reading == MethodReturnReading::TraitImpl {
        return Some(returned);
    }
    let container = match &selected.item.container {
        FunctionContainer::Inherent { self_ty } | FunctionContainer::TraitImpl { self_ty, .. } => {
            self_ty.as_str()
        }
        _ => return None,
    };
    // `impl<Arg> Raw<Arg>` makes `Arg` a parameter there, and a foreign
    // import makes it another crate's type.
    if container
        .split_once('<')
        .is_some_and(|(_, arguments)| contains_as_whole_word(arguments, impl_type))
        || file_imports_name_from_external_crate(context.index, &selected.file, impl_type)
    {
        return None;
    }
    let returned = if unwrapped {
        payload_type(&returned, context.index)?
    } else {
        returned
    };
    Some(match returned {
        ast::Type::RefType(borrowed) => borrowed.ty()?,
        owned => owned,
    })
}

/// `T` of a bare `Option<T>` or `Result<T, ..>` that no workspace type or
/// alias redefines.
fn payload_type(returned: &ast::Type, index: &RustIndex) -> Option<ast::Type> {
    let ast::Type::PathType(path) = returned else {
        return None;
    };
    let path = path.path()?;
    if path.qualifier().is_some() {
        return None;
    }
    let segment = path.segment()?;
    let name = segment.name_ref()?.text().to_string();
    if !matches!(name.as_str(), "Option" | "Result")
        || workspace_type_name_count(&name, index) != 0
        || workspace_type_alias_declared(&name, index)
    {
        return None;
    }
    match segment.generic_arg_list()?.generic_args().next()? {
        ast::GenericArg::TypeArg(argument) => argument.ty(),
        _ => None,
    }
}
