//! Lines `prettier` or an `eslint` style rule rewrote and nothing else
//! (#23485).
//!
//! The parser already drops what a formatter changes (quotes, commas,
//! semicolons, parentheses, line breaks). `Normal` adds the style rules whose
//! two forms mean the same for every value: braces around one statement, an
//! `else` after a branch that leaves, `(x) => { return y; }` and `(x) => y`,
//! `{ a: a }` and `{ a }`, quotes around a property name, `let` and `const`
//! for a name nothing writes, and line breaks in JSX text.

use super::super::restyled_lines::{RestyledLines, Statement as Unit, restyled_lines};
use super::parse::{nesting_over_budget, parse_on_worker, source_may_contain_jsx};
use super::source_type_for;
use oxc_allocator::{Allocator, TakeIn, Vec as ArenaVec};
use oxc_ast::ast::{
    ArrowFunctionExpression, AssignmentTargetPropertyIdentifier, BindingProperty, ClassElement,
    Declaration, DoWhileStatement, ForInStatement, ForOfStatement, ForStatement, IfStatement,
    JSXChild, MethodDefinitionKind, ObjectProperty, Program, PropertyKey, SimpleAssignmentTarget,
    Statement, VariableDeclaration, VariableDeclarationKind, WhileStatement,
};
use oxc_ast::{AstBuilder, AstKind};
use oxc_ast_visit::{Visit, VisitMut, walk, walk_mut};
use oxc_parser::{ParseOptions, Parser};
use oxc_span::{ContentEq, GetSpan};
use oxc_syntax::identifier::is_identifier_name;
use std::collections::HashSet;
use std::path::Path;

/// The restyled lines of both versions, or none when one of them cannot be
/// read.
pub(super) fn typescript_restyled_lines(path: &Path, new: &str, old: &str) -> RestyledLines {
    if nesting_over_budget(old, source_may_contain_jsx(path)).is_some() {
        return RestyledLines::default();
    }
    let (new_source, old_source) = (new.to_string(), old.to_string());
    parse_on_worker(path, new, move |path, _, allocator| {
        let new = read(path, &new_source, allocator)?;
        let old = read(path, &old_source, allocator)?;
        new.directives.content_eq(&old.directives).then(|| {
            restyled_lines(
                (&statements(&new.body), &new_source),
                (&statements(&old.body), &old_source),
            )
        })
    })
    .ok()
    .flatten()
    .unwrap_or_default()
}

fn read<'a>(path: &Path, source: &'a str, allocator: &'a Allocator) -> Option<&'a Program<'a>> {
    let options = ParseOptions {
        preserve_parens: false,
        ..ParseOptions::default()
    };
    let parsed = Parser::new(allocator, source, source_type_for(path))
        .with_options(options)
        .parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let mut program = parsed.program;
    let mut written = Written(HashSet::new());
    written.visit_program(&program);
    Normal {
        ast: AstBuilder::new(allocator),
        written: written.0,
    }
    .visit_program(&mut program);
    Some(allocator.alloc(program))
}

/// A statement or a class member.
#[derive(Clone, Copy)]
enum Node<'a> {
    Statement(&'a Statement<'a>),
    Member(&'a ClassElement<'a>),
}

fn statements<'a>(list: &'a [Statement<'a>]) -> Vec<Node<'a>> {
    list.iter().map(Node::Statement).collect()
}

impl Unit for Node<'_> {
    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Statement(one), Self::Statement(other)) => one.content_eq(other),
            (Self::Member(one), Self::Member(other)) => one.content_eq(other),
            _ => false,
        }
    }

    fn span(&self) -> (usize, usize) {
        let span = match self {
            Self::Statement(statement) => statement.span(),
            Self::Member(member) => member.span(),
        };
        (span.start as usize, span.end as usize)
    }

    fn definition(&self) -> Option<(&'static str, String)> {
        let declared = |declaration: &Declaration| {
            let name = declaration.id()?.name.to_string();
            match declaration {
                Declaration::FunctionDeclaration(_) => Some(("function", name)),
                Declaration::ClassDeclaration(_) => Some(("class", name)),
                _ => None,
            }
        };
        match self {
            Self::Statement(Statement::ExportNamedDeclaration(export)) => {
                export.declaration.as_ref().and_then(declared)
            }
            Self::Statement(statement) => statement.as_declaration().and_then(declared),
            Self::Member(ClassElement::MethodDefinition(method)) => {
                let kind = match (method.kind, method.r#static) {
                    (MethodDefinitionKind::Get, _) => "get",
                    (MethodDefinitionKind::Set, _) => "set",
                    (_, true) => "static",
                    (_, false) => "method",
                };
                Some((kind, method.key.static_name()?.to_string()))
            }
            Self::Member(_) => None,
        }
    }

    fn lists(&self) -> Vec<Vec<Self>> {
        let mut lists = Lists::default();
        match self {
            Self::Statement(statement) => lists.visit_statement(statement),
            Self::Member(member) => lists.visit_class_element(member),
        }
        lists.found
    }
}

/// The outermost statement and member lists of a node.
#[derive(Default)]
struct Lists<'a> {
    found: Vec<Vec<Node<'a>>>,
    depth: usize,
}

fn list_of<'a>(kind: AstKind<'a>) -> Option<Vec<Node<'a>>> {
    match kind {
        AstKind::BlockStatement(block) => Some(statements(&block.body)),
        AstKind::FunctionBody(body) => Some(statements(&body.statements)),
        AstKind::StaticBlock(block) => Some(statements(&block.body)),
        AstKind::SwitchCase(case) => Some(statements(&case.consequent)),
        AstKind::TSModuleBlock(block) => Some(statements(&block.body)),
        AstKind::ClassBody(class) => Some(class.body.iter().map(Node::Member).collect()),
        _ => None,
    }
}

impl<'a> Visit<'a> for Lists<'a> {
    fn enter_node(&mut self, kind: AstKind<'a>) {
        if let Some(list) = list_of(kind) {
            if self.depth == 0 {
                self.found.push(list);
            }
            self.depth += 1;
        }
    }

    fn leave_node(&mut self, kind: AstKind<'a>) {
        if list_of(kind).is_some() {
            self.depth -= 1;
        }
    }
}

/// The names some code of the file writes after their declaration.
struct Written(HashSet<String>);

impl<'a> Visit<'a> for Written {
    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        if let Some(name) = target.get_identifier_name() {
            self.0.insert(name.to_string());
        }
        walk::walk_simple_assignment_target(self, target);
    }

    fn visit_assignment_target_property_identifier(
        &mut self,
        target: &AssignmentTargetPropertyIdentifier<'a>,
    ) {
        self.0.insert(target.binding.name.to_string());
        walk::walk_assignment_target_property_identifier(self, target);
    }
}

/// One spelling for the ways to write the same.
struct Normal<'a> {
    ast: AstBuilder<'a>,
    written: HashSet<String>,
}

impl<'a> Normal<'a> {
    /// `s` as `{ s }`.
    fn brace(&self, statement: &mut Statement<'a>) {
        if !matches!(statement, Statement::BlockStatement(_)) {
            let span = statement.span();
            let inner = statement.take_in(self.ast.allocator);
            *statement = self.ast.statement_block(span, self.ast.vec1(inner));
        }
    }

    /// `"a"` as `a` where a property is named.
    fn name(&self, key: &mut PropertyKey<'a>, computed: bool) {
        if !computed
            && let PropertyKey::StringLiteral(text) = key
            && !text.lone_surrogates
            && is_identifier_name(&text.value)
        {
            *key = self
                .ast
                .property_key_static_identifier(text.span, text.value);
        }
    }
}

impl<'a> VisitMut<'a> for Normal<'a> {
    fn visit_statements(&mut self, list: &mut ArenaVec<'a, Statement<'a>>) {
        walk_mut::walk_statements(self, list);
        let mut at = 0;
        while at < list.len() {
            let last = at + 1 == list.len();
            if let Some(after) = else_after_leaving(&mut list[at], last, &self.ast) {
                for (offset, statement) in after.into_iter().enumerate() {
                    list.insert(at + 1 + offset, statement);
                }
            }
            at += 1;
        }
    }

    fn visit_if_statement(&mut self, branch: &mut IfStatement<'a>) {
        walk_mut::walk_if_statement(self, branch);
        self.brace(&mut branch.consequent);
        if let Some(otherwise) = &mut branch.alternate {
            // `else { if .. }` and `else if ..`.
            if let Statement::BlockStatement(block) = otherwise
                && matches!(block.body.as_slice(), [Statement::IfStatement(_)])
                && let Some(inner) = block.body.pop()
            {
                *otherwise = inner;
            }
            if !matches!(otherwise, Statement::IfStatement(_)) {
                self.brace(otherwise);
            }
        }
    }

    fn visit_while_statement(&mut self, statement: &mut WhileStatement<'a>) {
        walk_mut::walk_while_statement(self, statement);
        self.brace(&mut statement.body);
    }

    fn visit_do_while_statement(&mut self, statement: &mut DoWhileStatement<'a>) {
        walk_mut::walk_do_while_statement(self, statement);
        self.brace(&mut statement.body);
    }

    fn visit_for_statement(&mut self, statement: &mut ForStatement<'a>) {
        walk_mut::walk_for_statement(self, statement);
        self.brace(&mut statement.body);
    }

    fn visit_for_in_statement(&mut self, statement: &mut ForInStatement<'a>) {
        walk_mut::walk_for_in_statement(self, statement);
        self.brace(&mut statement.body);
    }

    fn visit_for_of_statement(&mut self, statement: &mut ForOfStatement<'a>) {
        walk_mut::walk_for_of_statement(self, statement);
        self.brace(&mut statement.body);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &mut ArrowFunctionExpression<'a>) {
        walk_mut::walk_arrow_function_expression(self, arrow);
        if !arrow.expression
            && arrow.body.directives.is_empty()
            && let [Statement::ReturnStatement(returned)] = arrow.body.statements.as_mut_slice()
            && let Some(value) = returned.argument.take()
        {
            let span = value.span();
            arrow.body.statements[0] = self.ast.statement_expression(span, value);
            arrow.expression = true;
        }
    }

    fn visit_object_property(&mut self, property: &mut ObjectProperty<'a>) {
        walk_mut::walk_object_property(self, property);
        self.name(&mut property.key, property.computed);
        // `{ __proto__ }` names a property, `{ __proto__: x }` sets the prototype.
        if !property.key.is_specific_static_name("__proto__") {
            property.shorthand = false;
        }
    }

    fn visit_binding_property(&mut self, property: &mut BindingProperty<'a>) {
        walk_mut::walk_binding_property(self, property);
        self.name(&mut property.key, property.computed);
        property.shorthand = false;
    }

    fn visit_variable_declaration(&mut self, declaration: &mut VariableDeclaration<'a>) {
        walk_mut::walk_variable_declaration(self, declaration);
        if declaration.kind == VariableDeclarationKind::Let
            && declaration.declarations.iter().all(|one| {
                one.init.is_some()
                    && one
                        .id
                        .get_binding_identifiers()
                        .iter()
                        .all(|name| !self.written.contains(name.name.as_str()))
            })
        {
            declaration.kind = VariableDeclarationKind::Const;
            for one in declaration.declarations.iter_mut() {
                one.kind = VariableDeclarationKind::Const;
            }
        }
    }

    fn visit_jsx_children(&mut self, children: &mut ArenaVec<'a, JSXChild<'a>>) {
        walk_mut::walk_jsx_children(self, children);
        for child in children.iter_mut() {
            if let JSXChild::Text(text) = child {
                text.value = self.ast.str(&rendered_text(&text.value));
            }
        }
        children.retain(|child| !matches!(child, JSXChild::Text(text) if text.value.is_empty()));
    }
}

/// JSX text as it is rendered: a line break and the blanks around it are one
/// blank between words and nothing beside a tag.
fn rendered_text(text: &str) -> String {
    let blank = |ch: char| ch == ' ' || ch == '\t' || ch == '\r';
    let count = text.split('\n').count();
    text.split('\n')
        .enumerate()
        .map(|(at, line)| {
            let line = if at > 0 {
                line.trim_start_matches(blank)
            } else {
                line
            };
            if at + 1 < count {
                line.trim_end_matches(blank)
            } else {
                line
            }
        })
        .filter(|line| !line.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The statements of the `else` of an `if` that leaves, taken out of it: they
/// run after the `if` either way. A name the `else` declares may only move
/// where nothing follows.
fn else_after_leaving<'a>(
    statement: &mut Statement<'a>,
    last: bool,
    ast: &AstBuilder<'a>,
) -> Option<ArenaVec<'a, Statement<'a>>> {
    let Statement::IfStatement(branch) = statement else {
        return None;
    };
    let leaves = matches!(&branch.consequent, Statement::BlockStatement(block)
    if matches!(
        block.body.last(),
        Some(
            Statement::ReturnStatement(_)
                | Statement::ThrowStatement(_)
                | Statement::BreakStatement(_)
                | Statement::ContinueStatement(_)
        )
    ));
    let declares = matches!(&branch.alternate, Some(Statement::BlockStatement(block))
        if block.body.iter().any(Statement::is_declaration));
    if !leaves || declares && !last {
        return None;
    }
    match branch.alternate.take()? {
        Statement::BlockStatement(mut block) => Some(block.body.take_in(ast.allocator)),
        other => Some(ast.vec1(other)),
    }
}

#[cfg(test)]
mod tests;
