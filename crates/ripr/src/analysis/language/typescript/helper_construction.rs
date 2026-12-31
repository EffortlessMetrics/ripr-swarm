//! Test-file helpers that construct the object a test calls (#23110).
//!
//! ```ts
//! const createModel = () => new Model({ fetch: fakeFetch });
//! it('streams', () => {
//!   const model = createModel();
//!   expect(model.parts(3)).toBe(3);
//! });
//! ```
//!
//! The receiver rules read `const model = new Model(..)`, so a test that
//! constructs its object in a helper named no receiver of the class. Like the
//! table forms, this rewrites the file's source and lets the unchanged
//! extractor run on it: `createModel()` becomes
//! `new Model(...createModel())`. No line moves, the helper is still called,
//! and the spread leaves the constructor's arguments unknown, because they
//! stand in the helper and not in the test. Every check of the direct form
//! (which class the name is, mocks, reassignment) then runs as it is.
//!
//! A helper qualifies when:
//!
//! - it is a function declaration that is never assigned, or a `const` bound
//!   to an arrow or function expression, and no generator;
//! - its name is bound once in the block that declares it, nested scopes
//!   included;
//! - its one `return` is its last statement and gives `new Model(..)`, or a
//!   `const` it bound to `new Model(..)` and used only to call methods on;
//! - its parameters and its body name the class only in types and after `new`.
//!
//! Only a call whose value a name takes or a member is read from is rewritten.
//! A call of an `async` helper has to be awaited there.

use super::instance_factories::{
    collect_returns, new_class_name, only_new_mentions, params_mention_class, span_text,
    word_offsets,
};
use super::module_entries::unwrap_type_wrappers;
use super::table_forms::Rewritten;
use super::tests_extract::{
    byte_preserving_code_mask, file_is_opaque, identifier_written_strictly,
};
use oxc_ast::ast::{
    AssignmentExpression, AssignmentTarget, BindingIdentifier, BindingPattern, BlockStatement,
    Expression, FormalParameters, Function, FunctionBody, FunctionType, Program, Statement,
    StaticMemberExpression, TSType, VariableDeclaration, VariableDeclarationKind,
    VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::operator::AssignmentOperator;
use oxc_syntax::scope::ScopeFlags;

/// Whether the file may hold such a helper, judged without a parse.
pub(crate) fn may_construct_in_helper(source: &str) -> bool {
    source.match_indices("new ").any(|(at, _)| {
        let before = source[..at].trim_end_matches(|ch: char| ch == '(' || ch.is_whitespace());
        if before.ends_with("return") || before.ends_with("=>") || before.ends_with("*/") {
            return true;
        }
        let Some(binding) = before.strip_suffix('=') else {
            return false;
        };
        let line = binding.rsplit('\n').next().unwrap_or_default();
        let name = line.rsplit_once("const ").map(|(_, rest)| {
            rest.split(|ch: char| !(ch == '_' || ch == '$' || ch.is_alphanumeric()))
                .next()
                .unwrap_or_default()
        });
        name.is_some_and(|name| !name.is_empty() && source.contains(&format!("return {name}")))
    })
}

/// The source with every readable helper call in its direct form.
pub(crate) fn constructions_in_place(program: &Program<'_>, source: &str) -> Option<Rewritten> {
    let code = byte_preserving_code_mask(source)?;
    if code.len() != source.len() || file_is_opaque(&code) {
        return None;
    }
    let read = running_text(program, source)?;
    let mut helpers = Helpers {
        source: &read,
        scopes: vec![program.span],
        found: Vec::new(),
    };
    helpers.visit_program(program);
    if helpers.found.is_empty() {
        return None;
    }
    let mut bindings = Bindings(Vec::new());
    bindings.visit_program(program);
    helpers.found.retain(|helper| {
        let named = bindings.0.iter();
        named
            .filter(|(name, at)| *name == helper.name && helper.scope.contains_inclusive(*at))
            .count()
            == 1
    });
    let mut calls = Calls {
        helpers: helpers.found,
        edits: Vec::new(),
    };
    calls.visit_program(program);
    Rewritten::of_edits(source, calls.edits)
}

/// `source` with every comment and type blanked, each byte at its place:
/// neither uses the class or the local it names.
fn running_text(program: &Program<'_>, source: &str) -> Option<String> {
    let mut types = Types(Vec::new());
    types.visit_program(program);
    let comments = program.comments.iter().map(|comment| comment.span);
    let mut bytes = source.as_bytes().to_vec();
    for span in comments.chain(types.0) {
        for byte in bytes.get_mut(span.start as usize..span.end as usize)? {
            if *byte != b'\n' {
                *byte = b' ';
            }
        }
    }
    String::from_utf8(bytes).ok()
}

struct Types(Vec<Span>);

impl<'a> Visit<'a> for Types {
    fn visit_ts_type(&mut self, written: &TSType<'a>) {
        self.0.push(written.span());
    }
}

struct Helper {
    name: String,
    class: String,
    asynchronous: bool,
    /// The program or block whose statement declares it.
    scope: Span,
}

struct Helpers<'s> {
    source: &'s str,
    scopes: Vec<Span>,
    found: Vec<Helper>,
}

impl Helpers<'_> {
    fn add(&mut self, name: &str, asynchronous: bool, class: Option<String>) {
        if let (Some(class), Some(scope)) = (class, self.scopes.last()) {
            self.found.push(Helper {
                name: name.to_string(),
                class,
                asynchronous,
                scope: *scope,
            });
        }
    }

    fn function_class(&self, function: &Function<'_>) -> Option<String> {
        if function.generator {
            return None;
        }
        block_class(&function.params, function.body.as_ref()?, self.source)
    }
}

impl<'a> Visit<'a> for Helpers<'_> {
    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        self.scopes.push(body.span);
        walk::walk_function_body(self, body);
        self.scopes.pop();
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.scopes.push(block.span);
        walk::walk_block_statement(self, block);
        self.scopes.pop();
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if function.r#type == FunctionType::FunctionDeclaration
            && let Some(id) = &function.id
            && !identifier_written_strictly(self.source, id.name.as_str())
        {
            let class = self.function_class(function);
            self.add(id.name.as_str(), function.r#async, class);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_variable_declaration(&mut self, declaration: &VariableDeclaration<'a>) {
        if declaration.kind == VariableDeclarationKind::Const {
            for declarator in &declaration.declarations {
                let (BindingPattern::BindingIdentifier(id), Some(init)) =
                    (&declarator.id, &declarator.init)
                else {
                    continue;
                };
                let (asynchronous, class) = match unwrap_type_wrappers(init) {
                    Expression::FunctionExpression(function) => {
                        (function.r#async, self.function_class(function))
                    }
                    Expression::ArrowFunctionExpression(arrow) if arrow.expression => {
                        let class = match arrow.body.statements.as_slice() {
                            [Statement::ExpressionStatement(value)] => {
                                new_class_name(unwrap_type_wrappers(&value.expression))
                            }
                            _ => None,
                        };
                        let class = class.filter(|class| {
                            names_class_only_to_build(
                                &arrow.params,
                                arrow.body.span,
                                self.source,
                                class,
                            )
                        });
                        (arrow.r#async, class)
                    }
                    Expression::ArrowFunctionExpression(arrow) => (
                        arrow.r#async,
                        block_class(&arrow.params, &arrow.body, self.source),
                    ),
                    _ => continue,
                };
                self.add(id.name.as_str(), asynchronous, class);
            }
        }
        walk::walk_variable_declaration(self, declaration);
    }
}

fn names_class_only_to_build(
    params: &FormalParameters<'_>,
    body: Span,
    source: &str,
    class: &str,
) -> bool {
    !params_mention_class(params, source, class)
        && only_new_mentions(span_text(source, body), class)
}

/// The class a block body constructs and returns.
fn block_class(
    params: &FormalParameters<'_>,
    body: &FunctionBody<'_>,
    source: &str,
) -> Option<String> {
    let mut returns = Vec::new();
    collect_returns(&body.statements, &mut returns);
    let (Statement::ReturnStatement(last), 1) = (body.statements.last()?, returns.len()) else {
        return None;
    };
    let returned = last.argument.as_ref()?;
    let class = match unwrap_type_wrappers(returned) {
        Expression::Identifier(local) => built_local_class(local.name.as_str(), body, source)?,
        _ => new_class_name(returned)?,
    };
    names_class_only_to_build(params, body.span, source, &class).then_some(class)
}

/// The class of `const local = new Model(..)` in `body`, when all it does with
/// `local` before returning it is call methods on it: `local.parts = fake` or
/// `patch(local)` can replace the method the test runs.
fn built_local_class(local: &str, body: &FunctionBody<'_>, source: &str) -> Option<String> {
    let (bound_at, class) = body.statements.iter().find_map(|statement| {
        let Statement::VariableDeclaration(declaration) = statement else {
            return None;
        };
        let mut built = declaration.declarations.iter();
        built.find_map(|declarator| match &declarator.id {
            BindingPattern::BindingIdentifier(id)
                if id.name == local && declaration.kind == VariableDeclarationKind::Const =>
            {
                Some((id.span.start, new_class_name(declarator.init.as_ref()?)?))
            }
            _ => None,
        })
    })?;
    let returned_at = body.statements.last()?.span();
    let text = span_text(source, body.span);
    word_offsets(text, local)
        .all(|at| {
            let position = body.span.start + at as u32;
            position == bound_at
                || position >= returned_at.start
                || calls_method(&text[at + local.len()..])
        })
        .then_some(class)
}

/// Whether `rest`, the text after a name, is `.method(..`.
fn calls_method(rest: &str) -> bool {
    rest.trim_start().strip_prefix('.').is_some_and(|member| {
        let method = member
            .trim_start()
            .trim_start_matches(|ch: char| ch == '_' || ch == '$' || ch.is_alphanumeric());
        method.starts_with('(')
    })
}

/// Every name the file binds and where.
struct Bindings(Vec<(String, Span)>);

impl<'a> Visit<'a> for Bindings {
    fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
        self.0.push((id.name.to_string(), id.span));
    }
}

struct Calls {
    helpers: Vec<Helper>,
    edits: Vec<(std::ops::Range<usize>, String)>,
}

impl Calls {
    /// Puts the construction around `value` when it is a helper's call.
    fn read(&mut self, value: &Expression<'_>) {
        let value = unwrap_type_wrappers(value);
        let (call, awaited) = match value {
            Expression::AwaitExpression(wait) => (unwrap_type_wrappers(&wait.argument), true),
            other => (other, false),
        };
        let Expression::CallExpression(call) = call else {
            return;
        };
        let Expression::Identifier(callee) = &call.callee else {
            return;
        };
        let helper = self.helpers.iter().find(|helper| {
            helper.name == callee.name.as_str() && helper.scope.contains_inclusive(call.span)
        });
        let Some(helper) = helper.filter(|helper| !call.optional && helper.asynchronous <= awaited)
        else {
            return;
        };
        let (start, end) = (value.span().start as usize, value.span().end as usize);
        self.edits
            .push((start..start, format!("new {}(...", helper.class)));
        self.edits.push((end..end, ")".to_string()));
    }
}

impl<'a> Visit<'a> for Calls {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (BindingPattern::BindingIdentifier(_), Some(init)) =
            (&declarator.id, &declarator.init)
        {
            self.read(init);
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if assignment.operator == AssignmentOperator::Assign
            && matches!(
                assignment.left,
                AssignmentTarget::AssignmentTargetIdentifier(_)
            )
        {
            self.read(&assignment.right);
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.read(&member.object);
        walk::walk_static_member_expression(self, member);
    }
}

#[cfg(test)]
mod tests;
