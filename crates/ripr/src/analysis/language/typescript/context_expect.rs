//! Checks through the context Vitest hands to a test (#23429).
//!
//! ```ts
//! it('has', (t) => { t.expect(has('x')).toBe(false); });
//! ```
//!
//! `t.expect` is Vitest's own `expect`, bound to this test. Like the zone
//! callbacks, this rewrites the file's source to the plain form and lets the
//! unchanged extractor run on it: `t.` becomes spaces, so no line and no
//! offset moves.
//!
//! Left as written:
//!
//! - a test that is not registered through `it` or `test` of `vitest`, or whose
//!   name the file binds again;
//! - a row test (`it.each(..)(..)`), whose first parameter is the row;
//! - a context that is destructured, bound again, assigned or written to, and
//!   one that may skip the test (`t.skip()`);
//! - a file that binds `expect` to anything but the import of `vitest`.

use super::table_forms::Rewritten;
use oxc_ast::ast::{
    Argument, BindingIdentifier, BindingPattern, CallExpression, Expression, FormalParameters,
    ImportDeclaration, ImportDeclarationSpecifier, Program, SimpleAssignmentTarget,
    StaticMemberExpression,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::Span;
use std::collections::{HashMap, HashSet};

const PACKAGE: &str = "vitest";

/// Links of a registration chain that keep the context the first parameter.
const PLAIN_LINKS: &[&str] = &["only", "concurrent", "sequential", "fails"];

/// Whether the file may check through a context.
pub(crate) fn may_expect_through_context(source: &str) -> bool {
    source.contains(".expect") && source.contains(PACKAGE)
}

/// The source with every readable `t.expect` written as `expect`.
pub(crate) fn plain_context_expects(program: &Program<'_>, source: &str) -> Option<Rewritten> {
    let mut names = Names::default();
    names.visit_program(program);
    let once = |name: &String| names.bound.get(name) == Some(&1);
    if names.bound.get("expect").copied().unwrap_or(0) != names.vitest_expects {
        return None;
    }
    let mut tests = ContextTests {
        tests: names.tests.iter().filter(|name| once(name)).collect(),
        namespaces: names.namespaces.iter().filter(|name| once(name)).collect(),
        blank: Vec::new(),
    };
    if tests.tests.is_empty() && tests.namespaces.is_empty() {
        return None;
    }
    tests.visit_program(program);
    let mut spans = tests.blank;
    spans.sort_by_key(|span| span.start);
    let mut text = String::with_capacity(source.len());
    let mut at = 0;
    for span in spans {
        let (start, end) = (span.start as usize, span.end as usize);
        // A line break before `.expect` could end the statement.
        if source.get(start..end)?.contains(['\n', '\r']) {
            continue;
        }
        text.push_str(source.get(at..start)?);
        text.extend(std::iter::repeat_n(' ', end - start));
        at = end;
    }
    if at == 0 {
        return None;
    }
    text.push_str(source.get(at..)?);
    Some(Rewritten::in_place(text))
}

/// What a file imports from Vitest, and how often it binds each name.
#[derive(Default)]
struct Names {
    /// Locals of `it` and `test`.
    tests: Vec<String>,
    /// Locals of `import * as vitest`.
    namespaces: Vec<String>,
    /// Bindings called `expect` that are Vitest's.
    vitest_expects: usize,
    bound: HashMap<String, usize>,
}

impl<'a> Visit<'a> for Names {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        if import.source.value == PACKAGE {
            for specifier in import.specifiers.iter().flatten() {
                match specifier {
                    ImportDeclarationSpecifier::ImportSpecifier(named) => {
                        let local = named.local.name.to_string();
                        match named.imported.name().as_str() {
                            "it" | "test" => self.tests.push(local),
                            "expect" if local == "expect" => self.vitest_expects += 1,
                            _ => {}
                        }
                    }
                    ImportDeclarationSpecifier::ImportNamespaceSpecifier(all) => {
                        self.namespaces.push(all.local.name.to_string());
                    }
                    ImportDeclarationSpecifier::ImportDefaultSpecifier(_) => {}
                }
            }
        }
        walk::walk_import_declaration(self, import);
    }

    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        *self.bound.entry(name.name.to_string()).or_default() += 1;
    }
}

struct ContextTests<'n> {
    tests: HashSet<&'n String>,
    namespaces: HashSet<&'n String>,
    /// What stands before each `expect`.
    blank: Vec<Span>,
}

impl ContextTests<'_> {
    /// Whether `callee` registers a test that is handed its context first.
    fn registers(&self, callee: &Expression<'_>) -> bool {
        let named = |names: &HashSet<&String>, name: &str| names.iter().any(|one| *one == name);
        match callee {
            Expression::Identifier(name) => named(&self.tests, name.name.as_str()),
            Expression::StaticMemberExpression(member) => {
                let link = member.property.name.as_str();
                match &member.object {
                    Expression::Identifier(all) if named(&self.namespaces, all.name.as_str()) => {
                        matches!(link, "it" | "test")
                    }
                    object => PLAIN_LINKS.contains(&link) && self.registers(object),
                }
            }
            _ => false,
        }
    }
}

/// The plain name of the first parameter.
fn context_name<'a>(params: &FormalParameters<'a>) -> Option<&'a str> {
    let first = params.items.first()?;
    match &first.pattern {
        BindingPattern::BindingIdentifier(name) if first.initializer.is_none() => {
            Some(name.name.as_str())
        }
        _ => None,
    }
}

impl<'a> Visit<'a> for ContextTests<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if self.registers(&call.callee) {
            for argument in call.arguments.iter().skip(1) {
                let name = match argument {
                    Argument::ArrowFunctionExpression(arrow) => context_name(&arrow.params),
                    Argument::FunctionExpression(function) => context_name(&function.params),
                    _ => None,
                };
                if let Some(name) = name {
                    let mut uses = ContextUses {
                        name,
                        bound: 0,
                        unreadable: false,
                        expects: Vec::new(),
                    };
                    uses.visit_argument(argument);
                    if uses.bound == 1 && !uses.unreadable {
                        self.blank.append(&mut uses.expects);
                    }
                    return;
                }
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// How one test uses the context called `name`.
struct ContextUses<'n> {
    name: &'n str,
    bound: usize,
    unreadable: bool,
    expects: Vec<Span>,
}

impl<'a> Visit<'a> for ContextUses<'_> {
    fn visit_binding_identifier(&mut self, name: &BindingIdentifier<'a>) {
        self.bound += usize::from(name.name == self.name);
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        let object = match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(name) => {
                self.unreadable |= name.name == self.name;
                None
            }
            SimpleAssignmentTarget::StaticMemberExpression(member) => Some(&member.object),
            SimpleAssignmentTarget::ComputedMemberExpression(member) => Some(&member.object),
            _ => None,
        };
        // `(t as any).expect = ..` writes to it too.
        if let Some(Expression::Identifier(object)) = object.map(Expression::get_inner_expression) {
            self.unreadable |= object.name == self.name;
        }
        walk::walk_simple_assignment_target(self, target);
    }

    /// `Object.assign(t, ..)` and its kin.
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if let Expression::StaticMemberExpression(member) = &call.callee
            && let Expression::Identifier(object) = &member.object
            && matches!(object.name.as_str(), "Object" | "Reflect")
        {
            self.unreadable |= call.arguments.iter().any(
                |argument| matches!(argument, Argument::Identifier(name) if name.name == self.name),
            );
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if let Expression::Identifier(object) = &member.object
            && object.name == self.name
        {
            match member.property.name.as_str() {
                "expect" if !member.optional => self
                    .expects
                    .push(Span::new(member.span.start, member.property.span.start)),
                "skip" => self.unreadable = true,
                _ => {}
            }
        }
        walk::walk_static_member_expression(self, member);
    }
}
