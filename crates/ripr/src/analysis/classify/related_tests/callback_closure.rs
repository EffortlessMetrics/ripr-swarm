//! A closure a test passes inline to a callee that declares, in its own
//! signature, what the closure receives (#17528).
//!
//! `with(1, |m| m.is_event())` types `m` nowhere in the test: the type comes
//! from the callee's bound (`fn with<F: Fn(&Meta) -> bool>(kind: u8, f: F)`).
//! The reach walk therefore read the closure as unexecuted and its parameter
//! as untyped. This module reads the one declaration the call resolves to and
//! answers two separate questions about such a closure:
//!
//! - [`Callbacks::runs`]: the callee is known, bounds the argument by one
//!   `Fn`/`FnMut`/`FnOnce` signature and calls that parameter by name in its
//!   own executed body, so the closure's body runs when the call does;
//! - [`Callbacks::types_parameter`]: the bound's argument at the closure
//!   parameter's position names the owner's type.
//!
//! Everything else refuses, so the name-only relation holds:
//!
//! - the closure must be a direct argument of the call, in the test's own
//!   function (not a `let`-bound closure handed over by name, not a boxed or
//!   borrowed closure, not a closure in a helper or a nested item);
//! - a path call must be a bare `name(..)` whose one declaration in the
//!   test's file is a module-level `fn` in the test's own item scope, with no
//!   local binding, import or macro definition of the name in the test;
//! - a method call must be the only spelling of its name in the test, and
//!   exactly one workspace inherent method of that name must type the call's
//!   receiver by the existing receiver rules. A trait method, a method of a
//!   dependency or the standard library (`iter().all(..)`) has no such
//!   declaration and refuses;
//! - the parameter is a plain identifier typed `impl Fn(..)` or by one of the
//!   fn's own type parameters carrying exactly one `Fn`-family bound; the
//!   closure declares as many parameters as the bound;
//! - a callee that only stores or forwards the parameter does not run it
//!   here.
//!
//! The owner's type is read from the bound's spelling under path authority,
//! not type inference and not the name alone: see
//! [`Callbacks::bound_names_owner_type`].

use super::super::owner_pin::{
    source_type_declaration_count, target_root, workspace_type_name_count,
};
use super::super::reveal::flattened_use_paths;
use super::{
    FunctionContainer, FunctionSummary, RustIndex, TestSummary, base_type_name,
    crate_name_unshadowed_in_file, enclosing_fn_binds, file_rebinds_type,
    indexed_library_module_path, inherent_receiver_call_resolves_with, invoked_closure,
    library_root_names_owner_type, member_qualifier, node_executes_in, own_crate_qualifier,
    owner_impl_is_root_item_of, owner_impl_is_top_level_item, root_library_names_owner_type,
};
use ra_ap_syntax::ast::{HasArgList, HasGenericArgs, HasGenericParams, HasName, HasTypeBounds};
use ra_ap_syntax::{AstNode, SyntaxKind, SyntaxNode, ast};
use std::collections::BTreeSet;
use std::path::Path;

/// The callee-bound reading for the closures of one test.
pub(super) struct Callbacks<'a> {
    pub(super) test: &'a TestSummary,
    pub(super) index: &'a RustIndex,
}

/// The declaration a closure argument is passed to.
struct Callee<'a> {
    summary: &'a FunctionSummary,
    /// The declaration in its file's own tree, so enclosing scopes are real.
    declared: ast::Fn,
    /// The parameter that receives the closure.
    parameter: String,
    /// The argument types of that parameter's one `Fn`-family bound.
    arguments: Vec<ast::Type>,
}

impl<'a> Callbacks<'a> {
    /// Whether `closure`'s body runs when the call it is an argument of does.
    pub(super) fn runs(&self, closure: &ast::ClosureExpr) -> bool {
        self.callee(closure).is_some_and(|callee| {
            let function = callee.declared.syntax();
            invoked_closure::bindings_of(function, &callee.parameter) == 1
                && callee.declared.body().is_some_and(|body| {
                    body.syntax().descendants().any(|node| {
                        ast::CallExpr::cast(node.clone()).is_some_and(|call| {
                            matches!(call.expr(), Some(ast::Expr::PathExpr(path))
                                if path.syntax().text() == callee.parameter.as_str())
                        }) && node_executes_in(&node, function, None)
                    })
                })
        })
    }

    /// Whether the callee's bound types `closure`'s parameter at `position`,
    /// a plain unannotated identifier, as `impl_type`, the type of `owner`.
    pub(super) fn types_parameter(
        &self,
        closure: &ast::ClosureExpr,
        position: usize,
        impl_type: &str,
        owner: &FunctionSummary,
    ) -> bool {
        let Some(parameter) = closure
            .param_list()
            .and_then(|list| list.params().nth(position))
        else {
            return false;
        };
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            return false;
        };
        if parameter.ty().is_some() || pattern.at_token().is_some() {
            return false;
        }
        self.callee(closure).is_some_and(|callee| {
            callee.arguments.get(position).is_some_and(|argument| {
                self.bound_names_owner_type(argument, impl_type, owner, &callee)
            })
        })
    }

    /// The one declaration the call around `closure` resolves to, when its
    /// parameter at the closure's position carries one `Fn`-family bound with
    /// as many arguments as the closure has parameters.
    fn callee(&self, closure: &ast::ClosureExpr) -> Option<Callee<'a>> {
        let arguments = closure.syntax().parent().and_then(ast::ArgList::cast)?;
        let position = arguments
            .args()
            .position(|argument| argument.syntax() == closure.syntax())?;
        let call = arguments.syntax().parent()?;
        // The fragment is the test's own function and the closure sits in it
        // directly, not in a nested item or a copied helper body.
        let mut functions = closure.syntax().ancestors().filter_map(ast::Fn::cast);
        let (Some(scope), None) = (functions.next(), functions.next()) else {
            return None;
        };
        if scope
            .name()
            .is_none_or(|name| name.text() != self.test.name)
        {
            return None;
        }
        let closure_parameters = closure.param_list().map_or(0, |list| list.params().count());
        let shaped =
            |summary: &'a FunctionSummary| self.shaped(summary, position, closure_parameters);
        if let Some(call) = ast::CallExpr::cast(call.clone()) {
            shaped(self.local_free_callee(&call, &scope)?)
        } else {
            self.typed_method_callee(&ast::MethodCallExpr::cast(call)?, &scope, &shaped)
        }
    }

    /// `summary` as a callee whose parameter at `position` is a plain
    /// identifier carrying one `Fn`-family bound of `arity` arguments.
    fn shaped(
        &self,
        summary: &'a FunctionSummary,
        position: usize,
        arity: usize,
    ) -> Option<Callee<'a>> {
        let declared = self.declared(&summary.file, &summary.name, summary.start_line)?;
        let parameter = declared.param_list()?.params().nth(position)?;
        let Some(ast::Pat::IdentPat(pattern)) = parameter.pat() else {
            return None;
        };
        if pattern.at_token().is_some() || pattern.ref_token().is_some() {
            return None;
        }
        let arguments = callable_bound_arguments(&declared, &parameter.ty()?)?;
        (arguments.len() == arity).then_some(Callee {
            summary,
            declared,
            parameter: pattern.name()?.text().to_string(),
            arguments,
        })
    }

    /// A bare `name(..)` call of the one `fn name` the test's file declares:
    /// a module-level function in the same item scope as the test, which an
    /// item of that scope cannot share with an import and a glob cannot
    /// shadow. The test itself must not rebind the name.
    fn local_free_callee(
        &self,
        call: &ast::CallExpr,
        scope: &ast::Fn,
    ) -> Option<&'a FunctionSummary> {
        let Some(ast::Expr::PathExpr(path)) = call.expr() else {
            return None;
        };
        let name = path.syntax().text().to_string();
        if name.is_empty()
            || !name
                .chars()
                .all(|ch| crate::analysis::name_letter::is_settled_name_letter(ch) || ch == '_')
        {
            return None;
        }
        let mut declarations = self
            .named(&name)
            .filter(|function| function.file == self.test.file);
        let (Some(callee), None) = (declarations.next(), declarations.next()) else {
            return None;
        };
        if callee.item.container != FunctionContainer::Free
            || callee.item.has_self_param
            || !callee.item.has_body
            || invoked_closure::bindings_of(scope.syntax(), &name) != 0
            || enclosing_fn_binds(call.syntax(), &name, &|_, _| false)
        {
            return None;
        }
        let declared = self.declared(&callee.file, &callee.name, callee.start_line)?;
        let test = self.declared(&self.test.file, &self.test.name, self.test.start_line)?;
        (declared.syntax().parent() == test.syntax().parent()).then_some(callee)
    }

    /// A `.name(..)` call, the only spelling of `name` in the test and in
    /// the calls its helpers lend it, whose receiver exactly one workspace
    /// inherent method of that name types.
    fn typed_method_callee(
        &self,
        call: &ast::MethodCallExpr,
        scope: &ast::Fn,
        shaped: &dyn Fn(&'a FunctionSummary) -> Option<Callee<'a>>,
    ) -> Option<Callee<'a>> {
        let name = call.name_ref()?.text().to_string();
        let spellings = scope
            .syntax()
            .descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| token.kind() == SyntaxKind::IDENT && token.text() == name)
            .count();
        // A call copied onto the test from a same-file helper would let the
        // receiver question below be answered by the helper's call instead.
        let helper_borne = self.test.calls.iter().any(|call| {
            call.name == name && !(self.test.start_line..=self.test.end_line).contains(&call.line)
        });
        if spellings != 1 || helper_borne {
            return None;
        }
        let inherent = |function: &&'a FunctionSummary| {
            function.item.has_self_param
                && function.item.has_body
                && matches!(function.item.container, FunctionContainer::Inherent { .. })
        };
        // The declarations are read before any receiver: a name no workspace
        // method declares with such a bound (`map`, `all`) costs no typing.
        if !self
            .named(&name)
            .filter(inherent)
            .any(|function| shaped(function).is_some())
        {
            return None;
        }
        let mut typed = self.named(&name).filter(inherent).filter(|function| {
            let FunctionContainer::Inherent { self_ty } = &function.item.container else {
                return false;
            };
            inherent_receiver_call_resolves_with(
                self.test,
                &name,
                base_type_name(self_ty),
                Some(self.index),
                Some(function),
                false,
                None,
            )
        });
        match (typed.next(), typed.next()) {
            (Some(callee), None) => shaped(callee),
            _ => None,
        }
    }

    /// Whether `argument`, one argument type of the callee's bound, names
    /// `impl_type`, the type of `owner`.
    ///
    /// The type is `Ty`, `&Ty` or `&mut Ty` (any lifetimes, no other generic
    /// argument), not hidden by a type parameter of the callee or its `impl`.
    /// A name alone is no authority (the index may hold only part of the
    /// workspace), so the spelling must be one of:
    ///
    /// - unqualified, where the owner's `impl` is a root item of the callee's
    ///   file and nothing there rebinds the name (the fn-parameter rule);
    /// - `crate::Ty` or `crate::<module>::Ty` in the owner's own library,
    ///   naming the crate-root export or the owner's module;
    /// - `krate::Ty` in the test's own file, where the test may spell the
    ///   owner's type through `krate` (the constructor rule, #14036/#17528);
    /// - unqualified and bound to one of the two paths above by the single
    ///   unrenamed `use` of the name in the callee's own item scope.
    fn bound_names_owner_type(
        &self,
        argument: &ast::Type,
        impl_type: &str,
        owner: &FunctionSummary,
        callee: &Callee<'_>,
    ) -> bool {
        let inner = match argument {
            ast::Type::RefType(reference) => reference.ty(),
            other => Some(other.clone()),
        };
        let Some(ast::Type::PathType(path)) = inner else {
            return false;
        };
        let Some(path) = path.path() else {
            return false;
        };
        let mut segments = Vec::new();
        for segment in path.segments() {
            let Some(name) = segment.name_ref() else {
                return false;
            };
            if segment.parenthesized_arg_list().is_some() || segment.ret_type().is_some() {
                return false;
            }
            segments.push((name.text().to_string(), segment.generic_arg_list()));
        }
        let Some(((last, generics), qualifier)) = segments.split_last() else {
            return false;
        };
        if last != impl_type
            || qualifier.iter().any(|(_, generics)| generics.is_some())
            || generics.as_ref().is_some_and(|list| {
                list.generic_args()
                    .any(|argument| !matches!(argument, ast::GenericArg::LifetimeArg(_)))
            })
            || type_parameter_in_scope(&callee.declared, impl_type)
        {
            return false;
        }
        let index = self.index;
        let file = callee.summary.file.as_path();
        let qualifier: Vec<String> = qualifier.iter().map(|(name, _)| name.clone()).collect();
        if !qualifier.is_empty() {
            return self.qualified_path_names_owner_type(&qualifier, impl_type, owner, callee);
        }
        (owner_impl_is_root_item_of(index, owner, file)
            && !file_rebinds_type(index, file, impl_type))
            || scope_import_of(&callee.declared, impl_type).is_some_and(|qualifier| {
                self.qualified_path_names_owner_type(&qualifier, impl_type, owner, callee)
            })
    }

    /// Whether `qualifier::ty`, read in the callee's file, is the owner's
    /// type: a `crate` path in the owner's own library, or one crate name in
    /// the test's own file.
    fn qualified_path_names_owner_type(
        &self,
        qualifier: &[String],
        ty: &str,
        owner: &FunctionSummary,
        callee: &Callee<'_>,
    ) -> bool {
        let index = self.index;
        let test = self.test;
        let file = callee.summary.file.as_path();
        match qualifier {
            [root, modules @ ..] if root == "crate" => {
                self.crate_path_names_owner_type(modules, ty, owner, file)
            }
            [krate] => {
                file == test.file
                    && workspace_type_name_count(ty, index) == 1
                    && ((own_crate_qualifier(index, test, owner) == Some(krate.as_str())
                        && root_library_names_owner_type(index, owner, ty))
                        || member_qualifier::member_test_names_owner_type(
                            index, test, owner, krate, ty,
                        ))
                    && crate_name_unshadowed_in_file(index, file, &callee.summary.body, krate)
            }
            _ => false,
        }
    }

    /// Whether `crate::<modules>::ty`, spelled in `file`, is the owner's
    /// type: `file` composes under the owner's default library root, and the
    /// path is the crate-root export of the type or the module path of the
    /// owner's file, which declares the type once with the owner's `impl` a
    /// top-level item.
    fn crate_path_names_owner_type(
        &self,
        modules: &[String],
        ty: &str,
        owner: &FunctionSummary,
        file: &Path,
    ) -> bool {
        let index = self.index;
        let no_src_dirs = BTreeSet::new();
        let Some(owner_root) = target_root(&owner.file, index, &no_src_dirs) else {
            return false;
        };
        if target_root(file, index, &no_src_dirs).as_deref() != Some(owner_root.as_path()) {
            return false;
        }
        let Some(package) = owner_root
            .ends_with(Path::new("src/lib.rs"))
            .then(|| owner_root.parent().and_then(Path::parent))
            .flatten()
        else {
            return false;
        };
        if modules.is_empty() {
            return library_root_names_owner_type(index, owner, package, ty);
        }
        owner
            .file
            .strip_prefix(package)
            .ok()
            .and_then(|relative| indexed_library_module_path(index, relative))
            .is_some_and(|module| module.as_slice() == modules)
            && owner_impl_is_top_level_item(index, owner)
            && index
                .files()
                .get(&owner.file)
                .is_some_and(|facts| source_type_declaration_count(&facts.source, ty) == 1)
    }

    /// The `fn name` whose `fn` keyword is on `line` of `file`, in the
    /// file's own syntax tree.
    fn declared(&self, file: &Path, name: &str, line: usize) -> Option<ast::Fn> {
        let snapshot = self.index.source_syntax.get(self.index, file)?;
        let tree = snapshot.tree()?;
        let mut found = tree
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| {
                function.name().is_some_and(|bound| bound.text() == name)
                    && function
                        .fn_token()
                        .is_some_and(|token| snapshot.line(token.text_range().start()) == line)
            });
        match (found.next(), found.next()) {
            (Some(function), None) => Some(function),
            _ => None,
        }
    }

    fn named(&self, name: &str) -> impl Iterator<Item = &'a FunctionSummary> + use<'a> {
        let functions = self.index.functions();
        self.index
            .call_identity_memos
            .function_positions_named(self.index, name)
            .iter()
            .filter_map(move |&position| functions.get(position))
    }
}

/// The argument types of the one `Fn`/`FnMut`/`FnOnce` bound on `ty`, a
/// parameter type of `function`: `impl Fn(A, B) -> R`, or one of the fn's own
/// type parameters bounded inline or in its `where` clause. No bound, two
/// callable bounds or any other shape is `None`.
fn callable_bound_arguments(function: &ast::Fn, ty: &ast::Type) -> Option<Vec<ast::Type>> {
    let mut bounds: Vec<ast::TypeBound> = Vec::new();
    match ty {
        ast::Type::ImplTraitType(opaque) => bounds.extend(opaque.type_bound_list()?.bounds()),
        ast::Type::PathType(path) => {
            let generic = path.syntax().text().to_string();
            let parameter =
                function
                    .generic_param_list()?
                    .generic_params()
                    .find_map(|parameter| match parameter {
                        ast::GenericParam::TypeParam(parameter)
                            if parameter
                                .name()
                                .is_some_and(|name| name.text() == generic.as_str()) =>
                        {
                            Some(parameter)
                        }
                        _ => None,
                    })?;
            if let Some(list) = parameter.type_bound_list() {
                bounds.extend(list.bounds());
            }
            if let Some(clause) = function.where_clause() {
                for predicate in clause.predicates() {
                    if predicate
                        .ty()
                        .is_some_and(|bounded| bounded.syntax().text() == generic.as_str())
                        && let Some(list) = predicate.type_bound_list()
                    {
                        bounds.extend(list.bounds());
                    }
                }
            }
        }
        _ => return None,
    }
    let mut callable = bounds.iter().filter_map(|bound| {
        let Some(ast::Type::PathType(path)) = bound.ty() else {
            return None;
        };
        let path = path.path()?;
        if path.qualifier().is_some() {
            return None;
        }
        let segment = path.segment()?;
        let name = segment.name_ref()?;
        let name = name.text();
        (name == "Fn" || name == "FnMut" || name == "FnOnce")
            .then(|| segment.parenthesized_arg_list())
            .flatten()
    });
    let (Some(signature), None) = (callable.next(), callable.next()) else {
        return None;
    };
    signature
        .type_args()
        .map(|argument| argument.ty())
        .collect()
}

/// Whether `function`, or an `impl`, `trait` or fn around it, declares a
/// type parameter called `name`.
fn type_parameter_in_scope(function: &ast::Fn, name: &str) -> bool {
    function.syntax().ancestors().any(|node| {
        let parameters = ast::Fn::cast(node.clone())
            .and_then(|item| item.generic_param_list())
            .or_else(|| ast::Impl::cast(node.clone()).and_then(|item| item.generic_param_list()))
            .or_else(|| ast::Trait::cast(node).and_then(|item| item.generic_param_list()));
        parameters.is_some_and(|list| {
            list.generic_params().any(|parameter| match parameter {
                ast::GenericParam::TypeParam(parameter) => {
                    parameter.name().is_some_and(|bound| bound.text() == name)
                }
                _ => false,
            })
        })
    })
}

/// The standard assertions whose first operands always run, with how many.
fn assertion_operands(name: &str) -> Option<usize> {
    match name {
        "assert" | "debug_assert" => Some(1),
        "assert_eq" | "assert_ne" | "debug_assert_eq" | "debug_assert_ne" => Some(2),
        _ => None,
    }
}

/// Whether a call in an evaluated operand of one of `function`'s standard
/// assertions resolves, for the operands that hold a closure.
///
/// The operand walk of the caller parses each operand on its own, anchored
/// at the invocation, so it refuses any operand that opens a scope. Here the
/// test body is parsed once more with each admitted bare `assert!(..)`
/// invocation read as a call (`!` blanked, every offset kept), which puts
/// the operand's closures in the test's real scopes. Only the operands the
/// macro always evaluates are read, only when they hold a closure, and each
/// call must still execute through [`invoked_closure`]. A function that
/// defines a macro, a qualified macro path and a brace or bracket invocation
/// are not read.
#[allow(
    clippy::too_many_arguments,
    reason = "the caller's walk inputs, passed on for the operands it refuses"
)]
pub(super) fn assertion_closure_operands_resolve(
    body: &str,
    function: &ast::Fn,
    callee: &str,
    index: &RustIndex,
    admitted: &dyn Fn(&ast::MacroCall) -> bool,
    resolves: &dyn Fn(SyntaxNode, Option<&SyntaxNode>) -> bool,
    callee_runs: invoked_closure::CalleeRuns<'_>,
    file_for_block_on: Option<&SyntaxNode>,
) -> bool {
    if !body.contains('|') {
        return false;
    }
    let mut invocations = Vec::new();
    for node in function.syntax().descendants() {
        if matches!(node.kind(), SyntaxKind::MACRO_RULES | SyntaxKind::MACRO_DEF) {
            return false;
        }
        let Some(call) = ast::MacroCall::cast(node) else {
            continue;
        };
        let Some(operands) = call
            .path()
            .and_then(|path| assertion_operands(path.syntax().text().to_string().trim()))
        else {
            continue;
        };
        let (Some(bang), Some(tree)) = (call.excl_token(), call.token_tree()) else {
            continue;
        };
        if tree.l_paren_token().is_none()
            || !tree.syntax().text().contains_char('|')
            || !tree.syntax().text().to_string().contains(callee)
            || !admitted(&call)
        {
            continue;
        }
        invocations.push((
            call.syntax().text_range().start(),
            usize::from(bang.text_range().start()),
            operands,
        ));
    }
    if invocations.is_empty() {
        return false;
    }
    let mut calls = body.as_bytes().to_vec();
    for (_, bang, _) in &invocations {
        match calls.get_mut(*bang) {
            Some(byte) if *byte == b'!' => *byte = b' ',
            _ => return false,
        }
    }
    let Ok(calls) = String::from_utf8(calls) else {
        return false;
    };
    let Some(parse) = index.source_syntax.parse_fragment(&calls) else {
        return false;
    };
    let Some(scope) = parse.tree().syntax().children().find_map(ast::Fn::cast) else {
        return false;
    };
    invocations.iter().any(|(start, _, operands)| {
        scope
            .syntax()
            .descendants()
            .filter_map(ast::CallExpr::cast)
            .find(|call| {
                call.syntax().text_range().start() == *start
                    && matches!(call.expr(), Some(ast::Expr::PathExpr(_)))
            })
            .and_then(|call| call.arg_list())
            .is_some_and(|arguments| {
                arguments.args().take(*operands).any(|operand| {
                    operand
                        .syntax()
                        .descendants()
                        .any(|node| ast::ClosureExpr::can_cast(node.kind()))
                        && operand.syntax().descendants().any(|node| {
                            resolves(node.clone(), None)
                                && invoked_closure::node_executes_through_invoked_closures(
                                    &node,
                                    scope.syntax(),
                                    callee_runs,
                                    file_for_block_on,
                                )
                        })
                })
            })
    })
}

/// The path qualifier of the single `use` that binds `name` in the item
/// scope holding `declared` (its module's items, or the file root): the
/// segments before `name`, with a leading `::` dropped. A renamed import, a
/// second import of the name, or none, is `None`; a glob is not an import of
/// the name and cannot shadow an explicit one.
fn scope_import_of(declared: &ast::Fn, name: &str) -> Option<Vec<String>> {
    let scope = declared
        .syntax()
        .ancestors()
        .skip(1)
        .find(|node| matches!(node.kind(), SyntaxKind::ITEM_LIST | SyntaxKind::SOURCE_FILE))?;
    let mut imports = Vec::new();
    for item in scope.children().filter_map(ast::Use::cast) {
        let text = item.syntax().text().to_string();
        for import in flattened_use_paths(&text) {
            let last = import.path.rsplit("::").next().unwrap_or("");
            if last != "*" && import.alias.as_deref().unwrap_or(last) == name {
                imports.push(import);
            }
        }
    }
    let [import] = imports.as_slice() else {
        return None;
    };
    if import.alias.is_some() {
        return None;
    }
    let mut segments: Vec<String> = import
        .path
        .trim_start_matches("::")
        .split("::")
        .map(str::to_string)
        .collect();
    segments.pop();
    (!segments.is_empty()).then_some(segments)
}
