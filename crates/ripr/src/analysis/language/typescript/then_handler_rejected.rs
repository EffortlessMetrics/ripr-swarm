//! Whether a changed line sits in the fulfilment handler of `p.then(handler)`
//! that no related test runs (#21650).
//!
//! `p.then(handler)` calls `handler` only when `p` fulfils. When `p` is an
//! owner parameter and every related test call passes a promise written as
//! `Promise.reject(..)`, the handler is skipped on every tested input, so an
//! exact assertion on the result passes on both versions of the handler.
//!
//! The reading is narrow. The handler is an inline function in the first
//! argument of `.then`, the receiver is the bare parameter and the owner
//! mentions that parameter nowhere else, so nothing before the `.then` can
//! turn a rejection into a fulfilment. Any call argument other than
//! `Promise.reject(..)` (written in place, or a `const` of the test body bound
//! to exactly that), any unreadable call, and a test file that rebinds or
//! patches `Promise` keep the earlier verdict.

use std::path::Path;

use oxc_ast::ast::{
    Argument, ArrowFunctionExpression, AssignmentTarget, BindingIdentifier, BindingPattern,
    CallExpression, Expression, FormalParameters, Function, IdentifierReference, NewExpression,
    StaticMemberExpression, VariableDeclarationKind, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::scope::ScopeFlags;

use super::parse::parse_on_worker;
use super::rounding_mode_guard::enumerated_call_arguments;
use super::*;

/// Owner text is a declaration, a class member or an object-literal member.
const WRAPPERS: [(&str, &str); 3] = [("", ""), ("class __ripr_owner__ { ", " }"), ("({ ", " })")];

/// The owner parameter whose `.then` handler holds the changed line, when
/// every related test call is shown to pass it a rejected promise.
pub(super) fn parameter_rejected_on_every_call(
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    all_tests: &[TypeScriptTest],
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<String> {
    let lines = super::classifier::owner_source_lines(owner, workspace_root)?;
    let changed = line.checked_sub(owner.start_line)?;
    let current = lines.get(changed)?;
    if current.trim() != line_text.trim() {
        return None;
    }
    let old = old_line_text.map(|old| {
        let mut lines = lines.clone();
        lines[changed] = old.to_string();
        lines.join("\n")
    });
    let line_start: usize = lines.iter().take(changed).map(|text| text.len() + 1).sum();
    let first = line_start + current.len() - current.trim_start().len();
    let significant = current.trim().trim_end_matches([',', ';']).trim_end().len();
    let (position, name) = handler_parameter(
        &owner.file,
        &lines.join("\n"),
        (first, first + significant),
        old.as_deref(),
    )?;

    let root = workspace_root?;
    let mut called = false;
    for candidate in candidates {
        if !candidate.relation.uses_oracle() {
            continue;
        }
        let calls = enumerated_call_arguments(
            owner,
            std::slice::from_ref(candidate),
            all_tests,
            alias_map,
            workspace_root,
        )?;
        let test = candidate.test;
        let file = super::read_source_text(&root.join(&test.file))?;
        if !promise_is_the_global(&test.file, &file) {
            return None;
        }
        for arguments in calls {
            let argument = arguments.get(position)?;
            if !argument_is_rejected(&test.file, &test.body_text, argument) {
                return None;
            }
            called = true;
        }
    }
    called.then_some(name)
}

/// The position and name of the parameter `p` for which the changed line is
/// inside `handler` of `p.then(handler, ..)`: the whole line is, or the edit
/// from `old_source` changed nothing outside that handler.
fn handler_parameter(
    file: &Path,
    owner_source: &str,
    line: (usize, usize),
    old_source: Option<&str>,
) -> Option<(usize, String)> {
    let reader = read_owner(file, owner_source)?;
    let old = old_source.and_then(|source| Some((source, read_owner(file, source)?)));
    reader.handlers.iter().find_map(|(name, (start, end))| {
        let outside = |source: &str, start: usize, end: usize| {
            Some((
                source.get(..start)?.to_string(),
                source.get(end..)?.to_string(),
            ))
        };
        let line_inside = *start <= line.0 && line.1 <= *end;
        let edit_inside = || {
            let (old_source, old) = old.as_ref()?;
            let new = outside(owner_source, *start, *end)?;
            old.handlers
                .iter()
                .any(|(other, (from, to))| {
                    other == name && outside(old_source, *from, *to).as_ref() == Some(&new)
                })
                .then_some(())
        };
        if !line_inside && edit_inside().is_none() {
            return None;
        }
        Some((reader.sole_parameter(name)?, name.clone()))
    })
}

/// Parse the owner's text; handler spans are byte offsets into `source`.
fn read_owner(file: &Path, source: &str) -> Option<OwnerReader> {
    for (prefix, suffix) in WRAPPERS {
        let wrapped = format!("{prefix}{source}{suffix}");
        let found = parse_on_worker(file, &wrapped, |file, text, allocator| {
            let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut reader = OwnerReader::default();
            reader.visit_program(&parsed.program);
            Some(reader)
        });
        if let Ok(Some(mut reader)) = found {
            for (_, (start, end)) in &mut reader.handlers {
                *start = start.checked_sub(prefix.len())?;
                *end = end.checked_sub(prefix.len())?;
            }
            return Some(reader);
        }
    }
    None
}

#[derive(Default)]
struct OwnerReader {
    /// The owner's parameters by position; `None` for any pattern but a plain
    /// name without a default.
    parameters: Option<Vec<Option<String>>>,
    bindings: Vec<String>,
    references: Vec<String>,
    /// `(receiver name, handler span)` of each `name.then(<function>, ..)`.
    handlers: Vec<(String, (usize, usize))>,
}

impl OwnerReader {
    /// The position of the parameter `name`, when the owner binds the name
    /// only as that parameter and reads it only once.
    fn sole_parameter(&self, name: &str) -> Option<usize> {
        let count = |names: &[String], name: &str| names.iter().filter(|n| *n == name).count();
        if count(&self.references, "arguments") + count(&self.references, "eval") > 0
            || count(&self.bindings, name) != 1
            || count(&self.references, name) != 1
        {
            return None;
        }
        self.parameters
            .as_ref()?
            .iter()
            .position(|parameter| parameter.as_deref() == Some(name))
    }

    /// The first function met in source order is the owner.
    fn owner_parameters(&mut self, params: &FormalParameters<'_>) {
        if self.parameters.is_none() {
            self.parameters = Some(
                params
                    .items
                    .iter()
                    .map(|param| match &param.pattern {
                        BindingPattern::BindingIdentifier(id) if param.initializer.is_none() => {
                            Some(id.name.to_string())
                        }
                        _ => None,
                    })
                    .collect(),
            );
        }
    }
}

impl<'a> Visit<'a> for OwnerReader {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bindings.push(id.name.to_string());
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.references.push(id.name.to_string());
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.owner_parameters(&arrow.params);
        walk::walk_arrow_function_expression(self, arrow);
    }

    fn visit_function(&mut self, func: &Function<'a>, flags: ScopeFlags) {
        self.owner_parameters(&func.params);
        walk::walk_function(self, func, flags);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = call.callee.without_parentheses()
            && member.property.name == "then"
            && let Expression::Identifier(receiver) = member.object.without_parentheses()
            && let Some(handler) = call.arguments.first().and_then(Argument::as_expression)
            && matches!(
                handler.without_parentheses(),
                Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
            )
        {
            let span = handler.span();
            self.handlers.push((
                receiver.name.to_string(),
                (span.start as usize, span.end as usize),
            ));
        }
        walk::walk_call_expression(self, call);
    }
}

/// `Promise.reject(..)` itself.
fn is_promise_reject(expression: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = expression.without_parentheses() else {
        return false;
    };
    matches!(
        &call.callee,
        Expression::StaticMemberExpression(member)
            if member.property.name == "reject"
                && matches!(&member.object, Expression::Identifier(id) if id.name == "Promise")
    )
}

/// The argument is `Promise.reject(..)`, or a name the test body binds once,
/// as a `const` of exactly that.
fn argument_is_rejected(file: &Path, body: &str, argument: &str) -> bool {
    let wrapped = format!("({argument});");
    let name = parse_on_worker(file, &wrapped, |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let oxc_ast::ast::Statement::ExpressionStatement(statement) =
            parsed.program.body.first()?
        else {
            return None;
        };
        if is_promise_reject(&statement.expression) {
            return Some(None);
        }
        match statement.expression.without_parentheses() {
            Expression::Identifier(id) => Some(Some(id.name.to_string())),
            _ => None,
        }
    });
    let Ok(Some(name)) = name else {
        return false;
    };
    let Some(name) = name else {
        return true;
    };
    parse_on_worker(file, body, move |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return false;
        }
        let mut constant = RejectedConstant {
            name: &name,
            bindings: 0,
            rejected: false,
        };
        constant.visit_program(&parsed.program);
        constant.bindings == 1 && constant.rejected
    })
    .unwrap_or(false)
}

struct RejectedConstant<'n> {
    name: &'n str,
    bindings: usize,
    rejected: bool,
}

impl<'a> Visit<'a> for RejectedConstant<'_> {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bindings += usize::from(id.name == self.name);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if declarator.kind == VariableDeclarationKind::Const
            && matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == self.name)
            && declarator.init.as_ref().is_some_and(is_promise_reject)
        {
            self.rejected = true;
        }
        walk::walk_variable_declarator(self, declarator);
    }
}

/// The test file leaves `Promise` alone: it binds no such name, and uses it
/// only to read a static member or to construct one.
fn promise_is_the_global(file: &Path, source: &str) -> bool {
    parse_on_worker(file, source, |file, text, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return false;
        }
        let mut uses = PromiseUses::default();
        uses.visit_program(&parsed.program);
        !uses.bound_or_patched && uses.references == uses.plain_reads
    })
    .unwrap_or(false)
}

#[derive(Default)]
struct PromiseUses {
    references: usize,
    /// References that are the object of a member read or a `new` callee.
    plain_reads: usize,
    bound_or_patched: bool,
}

fn is_promise(expression: &Expression<'_>) -> bool {
    matches!(expression.without_parentheses(), Expression::Identifier(id) if id.name == "Promise")
}

impl<'a> Visit<'a> for PromiseUses {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.bound_or_patched |= id.name == "Promise";
    }

    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.references += usize::from(id.name == "Promise");
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.plain_reads += usize::from(is_promise(&member.object));
        // `globalThis.Promise = ..` and the like.
        self.bound_or_patched |= member.property.name == "Promise";
        walk::walk_static_member_expression(self, member);
    }

    fn visit_new_expression(&mut self, expression: &NewExpression<'a>) {
        self.plain_reads += usize::from(is_promise(&expression.callee));
        walk::walk_new_expression(self, expression);
    }

    fn visit_assignment_target(&mut self, target: &AssignmentTarget<'a>) {
        if let AssignmentTarget::StaticMemberExpression(member) = target {
            self.bound_or_patched |= is_promise(&member.object);
        }
        walk::walk_assignment_target(self, target);
    }
}
