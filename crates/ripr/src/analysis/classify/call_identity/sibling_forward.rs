//! Whether a same-named method of another module's type only forwards to the
//! changed owner (#19948).
//!
//! `demo::b::C::check(..)` names `b`'s type, so it is no call of the owner
//! `a::C::check` (#19641). When the whole body of `b::C::check` is the tail
//! call `super::a::C::check(qty)` on its own parameters, the two calls take
//! the same input and give the same result, so a test of one is a test of the
//! other.
//!
//! The reading is a closed positive form: a body outside it keeps the
//! withheld credit. A call of the owner somewhere in the body is not enough,
//! because it may sit in a dead branch or a closure nothing calls, take
//! another input, or drop its result.
//!
//! - Every function on the way is a module-level item (an inherent method
//!   directly in a module-level `impl`, or a free `fn`) that is not `async`
//!   or generic, takes no `self`, and carries only inert attributes on
//!   itself, its `impl` and its modules. Its file is reached from the
//!   library root by a unique, ungated module chain.
//! - Its body holds no statement, only the call `path(p1, .., pn)` of its own
//!   parameters, each unchanged and in order.
//! - The path is resolved from the function's own module: `crate`, `self` and
//!   `super`, or a first segment that the module binds exactly once, by a
//!   `mod`, a `fn` or a `use` that itself starts at `crate`, `self` or
//!   `super`. A name only a glob or the prelude supplies is not read.
//! - The path names the owner, or one free `fn` of the same form.
//! - Each method named by a path is the only one of its type and name in its
//!   module, and is visible at the call: a private method is skipped by
//!   method resolution, which may then pick a trait's.

use super::{
    module_path_of, owner_impl_is_ungated_module_item, owner_module_chain_is_ungated,
    package_key_in, package_remaps_owner_module_paths, under_tests_dir,
};
use crate::analysis::classify::transitive_reach::indexed_declaration;
use crate::analysis::facts::{FunctionContainer, FunctionImplContext};
use crate::analysis::rust_index::{FunctionSummary, RustIndex};
use ra_ap_syntax::{
    AstNode, SyntaxKind, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasGenericParams, HasModuleItem, HasName, HasVisibility},
};

/// How many free functions one reading follows before the owner.
const MAX_FORWARDS: usize = 4;

/// Attributes that leave an item in place and its body as written.
const INERT_ATTRIBUTES: [&str; 13] = [
    "allow",
    "warn",
    "deny",
    "forbid",
    "expect",
    "doc",
    "must_use",
    "deprecated",
    "inline",
    "cold",
    "track_caller",
    "rustfmt",
    "clippy",
];

/// Whether `rival_module::self_type::name(..)`, for the owner's `name`, is a
/// method that only forwards its arguments to `owner`. Answered once per
/// owner and module.
pub(super) fn sibling_method_forwards_to_owner(
    index: &RustIndex,
    owner: &FunctionSummary,
    rival_module: &[String],
    self_type: &str,
) -> bool {
    *index
        .call_identity_memos
        .sibling_forwards
        .get_or_build(&(owner.id.0.clone(), rival_module.to_vec()), || {
            reads_as_forward(index, owner, rival_module, self_type).unwrap_or(false)
        })
}

fn reads_as_forward(
    index: &RustIndex,
    owner: &FunctionSummary,
    rival_module: &[String],
    self_type: &str,
) -> Option<bool> {
    let owner_module = module_path_of(owner, true)?;
    if package_remaps_owner_module_paths(index, owner)
        || only_method(index, owner, &owner_module, self_type)?.id != owner.id
    {
        return None;
    }
    let owner_fn = indexed_declaration(index, owner)?;
    let visibility = owner_fn.visibility()?.syntax().text().to_string();
    if !matches!(visibility.as_str(), "pub" | "pub(crate)")
        || !owner_impl_is_ungated_module_item(&owner_fn)
        || !owner_module_chain_is_ungated(index, &owner.file)
    {
        return None;
    }

    let rival = only_method(index, owner, rival_module, self_type)?;
    let mut function = indexed_declaration(index, rival)?;
    if function.visibility()?.syntax().text() != "pub" {
        return None;
    }
    let mut file = &rival.file;
    let mut module = rival_module.to_vec();
    let mut target = owner_module;
    target.extend([unraw(self_type), unraw(&owner.name)]);
    for _ in 0..=MAX_FORWARDS {
        if !owner_module_chain_is_ungated(index, file) {
            return None;
        }
        let scope = plain_item_scope(&function)?;
        let callee = resolve_call(&scope, &module, &forwarded_path(&function)?)?;
        if callee == target {
            return Some(true);
        }
        let (name, helper_module) = callee.split_last()?;
        let helper = only_free_function(index, owner, helper_module, name)?;
        function = indexed_declaration(index, helper)?;
        file = &helper.file;
        module = helper_module.to_vec();
    }
    None
}

/// The one method `self_type::name` of the owner's package whose `impl` sits
/// in `module`, when it is inherent, takes no `self`, and its `impl` spells
/// the type without a path.
fn only_method<'a>(
    index: &'a RustIndex,
    owner: &FunctionSummary,
    module: &[String],
    self_type: &str,
) -> Option<&'a FunctionSummary> {
    let method = only_function(index, owner, module, &owner.name, |function| {
        matches!(&function.impl_context,
            FunctionImplContext::Impl { self_type: own } if own == self_type)
    })?;
    let FunctionContainer::Inherent { self_ty } = &method.item.container else {
        return None;
    };
    let head = self_ty.split('<').next().unwrap_or_default();
    (!method.item.has_self_param && !head.contains("::")).then_some(method)
}

/// The one free `fn` of `name` in `module` of the owner's package.
fn only_free_function<'a>(
    index: &'a RustIndex,
    owner: &FunctionSummary,
    module: &[String],
    name: &str,
) -> Option<&'a FunctionSummary> {
    only_function(index, owner, module, name, |function| {
        function.item.container == FunctionContainer::Free
    })
}

fn only_function<'a>(
    index: &'a RustIndex,
    owner: &FunctionSummary,
    module: &[String],
    name: &str,
    kind: impl Fn(&FunctionSummary) -> bool,
) -> Option<&'a FunctionSummary> {
    let package = package_key_in(index, &owner.file);
    let mut found = index
        .call_identity_memos
        .function_positions_named(index, name.trim_start_matches("r#"))
        .iter()
        .filter_map(|position| index.functions().get(*position))
        .filter(|function| {
            kind(function)
                && !under_tests_dir(&function.file)
                && module_path_of(function, true).is_some_and(|path| path == module)
                && package_key_in(index, &function.file) == package
        });
    let only = found.next()?;
    found.next().is_none().then_some(only)
}

/// The module that holds `function` directly, or holds its inherent `impl`
/// directly, when nothing on the way up can remove or rewrite the item.
fn plain_item_scope(function: &ast::Fn) -> Option<SyntaxNode> {
    if !attributes_are_inert(function) {
        return None;
    }
    let mut holder = function.syntax().parent()?;
    if ast::AssocItemList::can_cast(holder.kind()) {
        let block = holder.parent().and_then(ast::Impl::cast)?;
        if block.trait_().is_some()
            || block.generic_param_list().is_some()
            || !attributes_are_inert(&block)
        {
            return None;
        }
        holder = block.syntax().parent()?;
    }
    let scope = holder.clone();
    loop {
        if let Some(file) = ast::SourceFile::cast(holder.clone()) {
            return attributes_are_ungated(&file).then_some(scope);
        }
        let module = ast::ItemList::cast(holder)
            .and_then(|list| list.syntax().parent())
            .and_then(ast::Module::cast)?;
        if !attributes_are_inert(&module) {
            return None;
        }
        holder = module.syntax().parent()?;
    }
}

fn attribute_heads(item: &dyn HasAttrs) -> impl Iterator<Item = Option<String>> {
    ast::attrs_including_inner(item).map(|attr| {
        attr.path()
            .and_then(|path| path.first_segment())
            .map(|segment| unraw(&segment.syntax().to_string()))
    })
}

fn attributes_are_inert(item: &dyn HasAttrs) -> bool {
    attribute_heads(item)
        .all(|head| head.is_some_and(|head| INERT_ATTRIBUTES.contains(&head.as_str())))
}

/// The file's own attributes (`#![no_std]`, `#![feature(..)]`) hold no gate.
fn attributes_are_ungated(file: &ast::SourceFile) -> bool {
    attribute_heads(file)
        .all(|head| head.is_some_and(|head| !matches!(head.as_str(), "cfg" | "cfg_attr")))
}

/// The path a function calls, when its whole body is that one call on its own
/// parameters, unchanged and in order.
fn forwarded_path(function: &ast::Fn) -> Option<Vec<String>> {
    if function.async_token().is_some()
        || function.generic_param_list().is_some()
        || function
            .syntax()
            .descendants()
            .any(|node| node.kind() == SyntaxKind::ERROR)
    {
        return None;
    }
    let list = function.param_list()?;
    if list.self_param().is_some() {
        return None;
    }
    let parameters = list
        .params()
        .map(|parameter| match parameter.pat()? {
            ast::Pat::IdentPat(pattern)
                if pattern.ref_token().is_none()
                    && pattern.pat().is_none()
                    && parameter.attrs().next().is_none() =>
            {
                Some(unraw(&pattern.name()?.text()))
            }
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;

    let body = function.body()?;
    let statements = body.stmt_list()?;
    if body.modifier().is_some()
        || body.attrs().next().is_some()
        || statements.attrs().next().is_some()
        || statements.statements().next().is_some()
    {
        return None;
    }
    let Some(ast::Expr::CallExpr(call)) = statements.tail_expr() else {
        return None;
    };
    if call.attrs().next().is_some() {
        return None;
    }
    let arguments = call
        .arg_list()?
        .args()
        .map(|argument| match path_of(&argument)?.as_slice() {
            [name] => Some(name.clone()),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let callee = path_of(&call.expr()?)?;
    // A parameter shadows a function of its name.
    let shadowed = matches!(callee.as_slice(), [name] if parameters.contains(name));
    (arguments == parameters && !shadowed).then_some(callee)
}

/// The segments of a plain path expression: no attribute, leading `::`,
/// generic argument or qualified self type.
fn path_of(expr: &ast::Expr) -> Option<Vec<String>> {
    let ast::Expr::PathExpr(expr) = expr else {
        return None;
    };
    let path = expr.path()?;
    if expr.attrs().next().is_some() || path.first_segment()?.coloncolon_token().is_some() {
        return None;
    }
    path.segments()
        .map(|segment| {
            let name = segment.name_ref()?;
            (segment.syntax().text() == name.syntax().text()).then(|| unraw(&name.text()))
        })
        .collect()
}

/// `path`, called in the module `scope` that sits at `module`, from the crate
/// root.
fn resolve_call(scope: &SyntaxNode, module: &[String], path: &[String]) -> Option<Vec<String>> {
    if let Some(anchored) = from_keyword(module, path) {
        return Some(anchored);
    }
    let (first, rest) = path.split_first()?;
    let mut resolved = only_binding(scope, module, first)?;
    resolved.extend_from_slice(rest);
    Some(resolved)
}

/// A path that starts at `crate`, `self` or `super`, from the crate root.
fn from_keyword(module: &[String], path: &[String]) -> Option<Vec<String>> {
    let (first, mut rest) = path.split_first()?;
    let mut base = module.to_vec();
    match first.as_str() {
        "crate" => base.clear(),
        "self" => {}
        "super" => {
            base.pop()?;
        }
        _ => return None,
    }
    if first != "crate" {
        while let Some((next, after)) = rest.split_first()
            && next == "super"
        {
            base.pop()?;
            rest = after;
        }
    }
    base.extend_from_slice(rest);
    Some(base)
}

/// What the module `scope` binds `name` to, from the crate root, when one
/// `mod`, `fn` or keyword-anchored `use` is the only item that binds it. An
/// explicit binding wins over a glob, and a second one is a compile error
/// unless a gate removes it or it sits in another namespace; both refuse.
fn only_binding(scope: &SyntaxNode, module: &[String], name: &str) -> Option<Vec<String>> {
    let items: Vec<ast::Item> = match ast::SourceFile::cast(scope.clone()) {
        Some(file) => file.items().collect(),
        None => ast::ItemList::cast(scope.clone())?.items().collect(),
    };
    let mut bound = Vec::new();
    for item in &items {
        match item {
            ast::Item::Use(import) => {
                let mut leaves = Vec::new();
                super::expand_use_tree(&import.use_tree()?, &[], false, &mut leaves);
                for (path, renamed, external) in leaves {
                    let mut path: Vec<String> = path.iter().map(|part| unraw(part)).collect();
                    if path.len() > 1 && path.last().is_some_and(|last| last == "self") {
                        path.pop();
                    }
                    let binds = renamed
                        .as_deref()
                        .map(unraw)
                        .or_else(|| path.last().cloned());
                    if binds.as_deref() != Some(name) {
                        continue;
                    }
                    let plain = !external && import.attrs().next().is_none();
                    bound.push(plain.then(|| from_keyword(module, &path)).flatten());
                }
            }
            ast::Item::Module(_) | ast::Item::Fn(_) => {
                let named = ast::AnyHasName::cast(item.syntax().clone())?.name()?;
                if unraw(&named.text()) == name {
                    let mut path = module.to_vec();
                    path.push(name.to_string());
                    bound.push(Some(path));
                }
            }
            ast::Item::ExternCrate(_) => {
                if item
                    .syntax()
                    .descendants_with_tokens()
                    .filter_map(|element| element.into_token())
                    .any(|token| unraw(token.text()) == name)
                {
                    bound.push(None);
                }
            }
            other => {
                if ast::AnyHasName::cast(other.syntax().clone())
                    .and_then(|named| named.name())
                    .is_some_and(|named| unraw(&named.text()) == name)
                {
                    bound.push(None);
                }
            }
        }
    }
    match bound.as_mut_slice() {
        [only] => only.take(),
        _ => None,
    }
}

fn unraw(name: &str) -> String {
    name.trim_start_matches("r#").to_string()
}
