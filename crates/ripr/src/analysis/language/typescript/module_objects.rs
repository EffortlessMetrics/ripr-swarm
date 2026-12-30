//! What a destructure of a module reads (#22791):
//!
//! ```ts
//! const { run } = ns;         // the module's own `run`
//! const { run } = ns.other;   // whatever `other` holds under that name
//! ```

use std::collections::BTreeSet;
use std::path::Path;

use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, ExportDefaultDeclaration, ExportSpecifier,
    Expression, Function, FunctionBody, IdentifierReference, ObjectExpression, ObjectProperty,
    ObjectPropertyKind, Program, Statement, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_syntax::scope::ScopeFlags;

use super::parse::parse_on_worker;
use super::{decode_source_bytes, normalize_crlf};

/// What is read off the module an initializer starts with.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Read<'a> {
    /// The module itself: `ns`, `ns as any`, `ns ?? {}`.
    Whole,
    /// One member of it, or what that member gives: `ns.other`,
    /// `ns?.["other"]`, `ns.make()`.
    Member(&'a str),
    /// Anything behind that: `ns.a.b`, `ns[key]`.
    Beyond,
}

/// Reads what follows the name or the `require(..)` of a module.
pub(super) fn read_after(tail: &str) -> Read<'_> {
    let Some((name, rest)) = member(tail) else {
        return if past_wrappers(tail)
            .trim_start_matches("?.")
            .starts_with(['(', '['])
        {
            Read::Beyond
        } else {
            Read::Whole
        };
    };
    let rest = past_call(rest);
    if member(rest).is_some() || past_wrappers(rest).starts_with(['(', '[', '`']) {
        Read::Beyond
    } else {
        Read::Member(name)
    }
}

/// `text` behind the brackets that close around the module, `!` and `as T)`.
fn past_wrappers(text: &str) -> &str {
    let mut text = text.trim_start();
    loop {
        let next = text.trim_start_matches([')', '!']).trim_start();
        // `(ns as any).other`: the cast ends with its bracket.
        let next = match next
            .strip_prefix("as ")
            .and_then(|cast| cast.split_once(')'))
        {
            Some((_, after)) => after.trim_start(),
            None => next,
        };
        if next.len() == text.len() {
            return text;
        }
        text = next;
    }
}

/// `text` behind the call it starts with.
fn past_call(text: &str) -> &str {
    let called = past_wrappers(text);
    let mut depth = 0usize;
    for (at, c) in called.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    return &called[at + 1..];
                }
            }
            _ if depth == 0 => return text,
            _ => {}
        }
    }
    text
}

/// The member that `text` starts by reading, and what follows it.
fn member(text: &str) -> Option<(&str, &str)> {
    let text = past_wrappers(text);
    let (key, is_optional) = match text.strip_prefix("?.") {
        Some(key) => (key, true),
        None => (text, false),
    };
    if let Some(key) = key.trim_start().strip_prefix('[') {
        let key = key.trim_start();
        let quote = key
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\'' | '`'))?;
        let (name, rest) = key.get(1..)?.split_once(quote)?;
        return Some((name, rest.trim_start().strip_prefix(']')?));
    }
    let key = if is_optional {
        key
    } else {
        key.strip_prefix('.')?
    };
    let key = key.trim_start();
    let end = key
        .find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '$')))
        .unwrap_or(key.len());
    (end > 0).then(|| (&key[..end], &key[end..]))
}

/// The objects written out in `file` that hold a name of the file, or a
/// function that uses it, under that same name: `("api", "run")` for `export const api = { run }`, `"default"`
/// for the default export.
pub(super) fn objects_with_own_names(root: &Path, file: &Path) -> BTreeSet<(String, String)> {
    crate::analysis::committed_source::read_source_bytes(root, file)
        .ok()
        .flatten()
        .and_then(decode_source_bytes)
        .map(normalize_crlf)
        .and_then(|source| {
            parse_on_worker(file, &source, |file, source, allocator| {
                let kind = super::source_type_for(file);
                let parsed = oxc_parser::Parser::new(allocator, source, kind).parse();
                objects_of(&parsed.program)
            })
            .ok()
        })
        .unwrap_or_default()
}

fn objects_of(program: &Program<'_>) -> BTreeSet<(String, String)> {
    let mut objects = Objects::default();
    objects.visit_program(program);
    // `export { api as tools }`, `export default api`
    for (exported, local) in &objects.other_names {
        let held: Vec<String> = objects
            .found
            .iter()
            .filter(|(object, _)| object == local)
            .map(|(_, held)| held.clone())
            .collect();
        for held in held {
            objects.found.insert((exported.clone(), held));
        }
    }
    objects.found
}

/// Whether `value` is the file's own `name`, or runs it (`(x) => name(x)`).
fn reads_name(value: &Expression<'_>, name: &str) -> bool {
    struct Reads<'n> {
        name: &'n str,
        found: bool,
    }
    impl<'a> Visit<'a> for Reads<'_> {
        fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
            self.found |= id.name.as_str() == self.name;
        }
        fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
            // `run: function run() { .. run() .. }` calls itself.
            let is_itself = function.id.as_ref().is_some_and(|id| id.name == self.name);
            if !is_itself {
                walk::walk_function(self, function, flags);
            }
        }
    }
    let mut reads = Reads { name, found: false };
    reads.visit_expression(value);
    reads.found
}

#[derive(Default)]
struct Objects {
    found: BTreeSet<(String, String)>,
    /// The exported and the local name of what the file gives another name.
    other_names: Vec<(String, String)>,
}

impl Objects {
    fn note(&mut self, name: &str, value: &Expression<'_>) {
        match value.get_inner_expression() {
            Expression::ObjectExpression(object) => self.note_object(name, object),
            // `Object.freeze({ run })`
            Expression::CallExpression(call) => {
                if let Some(Argument::ObjectExpression(object)) = call.arguments.first() {
                    self.note_object(name, object);
                }
            }
            // `export const make = () => ({ run })`
            Expression::ArrowFunctionExpression(function) => {
                match function.body.statements.first() {
                    Some(Statement::ExpressionStatement(given)) if function.expression => {
                        self.note(name, &given.expression);
                    }
                    _ => self.note_returned(name, &function.body),
                }
            }
            Expression::FunctionExpression(function) => {
                if let Some(body) = &function.body {
                    self.note_returned(name, body);
                }
            }
            _ => {}
        }
    }

    fn note_returned(&mut self, name: &str, body: &FunctionBody<'_>) {
        for statement in &body.statements {
            if let Statement::ReturnStatement(given) = statement
                && let Some(value) = &given.argument
            {
                self.note(name, value);
            }
        }
    }

    fn note_object(&mut self, name: &str, object: &ObjectExpression<'_>) {
        for property in &object.properties {
            if let ObjectPropertyKind::ObjectProperty(property) = property
                && let Some(key) = property.key.static_name()
                && reads_name(&property.value, &key)
            {
                self.found.insert((name.to_string(), key.to_string()));
            }
        }
    }
}

impl<'a> Visit<'a> for Objects {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let (Some(name), Some(value)) = (declarator.id.get_identifier_name(), &declarator.init) {
            self.note(name.as_str(), value);
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let (Some(name), Some(body)) = (&function.id, &function.body) {
            self.note_returned(name.name.as_str(), body);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_export_specifier(&mut self, specifier: &ExportSpecifier<'a>) {
        self.other_names.push((
            specifier.exported.name().to_string(),
            specifier.local.name().to_string(),
        ));
    }

    // `module.exports = { api: { run } }`
    fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
        if let Some(name) = property.key.static_name() {
            self.note(&name, &property.value);
        }
        walk::walk_object_property(self, property);
    }

    // `exports.api = { run }`
    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        match &assignment.left {
            AssignmentTarget::StaticMemberExpression(member) => {
                // `api.run = run`
                if let Expression::Identifier(object) = &member.object
                    && reads_name(&assignment.right, member.property.name.as_str())
                {
                    self.found
                        .insert((object.name.to_string(), member.property.name.to_string()));
                }
                self.note(member.property.name.as_str(), &assignment.right);
            }
            AssignmentTarget::AssignmentTargetIdentifier(name) => {
                self.note(name.name.as_str(), &assignment.right);
            }
            _ => {}
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_export_default_declaration(&mut self, export: &ExportDefaultDeclaration<'a>) {
        if let Some(value) = export.declaration.as_expression() {
            self.note("default", value);
            if let Expression::Identifier(local) = value.get_inner_expression() {
                self.other_names
                    .push(("default".to_string(), local.name.to_string()));
            }
        }
        walk::walk_export_default_declaration(self, export);
    }
}

#[cfg(test)]
#[path = "module_objects_tests.rs"]
mod tests;
