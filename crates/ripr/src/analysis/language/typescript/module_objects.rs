//! What a destructure of a module reads (#22791):
//!
//! ```ts
//! const { run } = ns;         // the module's own `run`
//! const { run } = ns.other;   // whatever `other` holds under that name
//! ```

use std::collections::{BTreeMap, BTreeSet};
use std::ops::RangeInclusive;
use std::path::Path;

use oxc_ast::ast::{
    Argument, AssignmentExpression, AssignmentTarget, Class, ExportDefaultDeclaration,
    ExportDefaultDeclarationKind, ExportSpecifier, Expression, Function, FunctionBody,
    IdentifierReference, ImportDeclaration, ImportExpression, ObjectExpression, ObjectProperty,
    ObjectPropertyKind, Program, PropertyKind, Statement, StaticMemberExpression, TSTypeQuery,
    ThisExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use super::parse::parse_on_worker;
use super::{decode_source_bytes, normalize_crlf};

/// The last member that is read off the module an initializer starts with, or
/// what that member gives: `other` for `ns.other`, `ns?.["other"]`,
/// `ns.a.other` and `ns.other()`. `None` for the module itself (`ns`,
/// `ns as any`) and for what the text does not name (`ns[key]`).
pub(super) fn member_after(tail: &str) -> Option<&str> {
    let mut named = None;
    let mut rest = tail;
    while let Some((name, after)) = member(rest) {
        named = Some(name);
        rest = past_call(after);
    }
    let beyond = past_wrappers(rest)
        .trim_start_matches("?.")
        .starts_with(['(', '[', '`']);
    named.filter(|_| !beyond)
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

/// The objects written out in a file, each by its name and one of its keys.
#[derive(Debug, Default)]
pub(crate) struct ModuleObjects {
    /// The lines of each function or literal under the key that has nothing to
    /// do with what the file calls so: `("other", "run")` for
    /// `export const other = { run: () => 2 }`.
    others: BTreeMap<(String, String), Vec<RangeInclusive<usize>>>,
    /// What may be the file's own: `{ run }`, `{ run: (x) => run(x) }`, and
    /// what is not read.
    own: BTreeSet<(String, String)>,
}

impl ModuleObjects {
    pub(super) fn read(root: &Path, file: &Path) -> Self {
        crate::analysis::committed_source::read_source_bytes(root, file)
            .ok()
            .flatten()
            .and_then(decode_source_bytes)
            .map(normalize_crlf)
            .map(|source| Self::of(file, &source))
            .unwrap_or_default()
    }

    fn of(file: &Path, source: &str) -> Self {
        parse_on_worker(file, source, |file, source, allocator| {
            let kind = super::source_type_for(file);
            let parsed = oxc_parser::Parser::new(allocator, source, kind).parse();
            objects_of(&parsed.program, source)
        })
        .unwrap_or_default()
    }

    /// Whether each `object` of the file holds under `name` something else than
    /// the function that starts on `line`.
    pub(super) fn hold_another(&self, object: &str, name: &str, line: usize) -> bool {
        let key = (object.to_string(), name.to_string());
        !self.own.contains(&key)
            && self
                .others
                .get(&key)
                .is_some_and(|places| !places.iter().any(|lines| lines.contains(&line)))
    }
}

fn objects_of(program: &Program<'_>, source: &str) -> ModuleObjects {
    let mut declared = Declared::default();
    declared.visit_program(program);
    let mut reader = Reader {
        source,
        declared: declared.0,
        objects: ModuleObjects::default(),
        other_names: Vec::new(),
    };
    reader.visit_program(program);
    let mut objects = reader.objects;
    // `export { api as tools }`, `export default api`
    for (exported, local) in &reader.other_names {
        let named = |(object, key): &(String, String)| {
            (object == local).then(|| (exported.clone(), key.clone()))
        };
        let own: Vec<_> = objects.own.iter().filter_map(named).collect();
        objects.own.extend(own);
        let others: Vec<_> = objects
            .others
            .iter()
            .filter_map(|(key, lines)| Some((named(key)?, lines.clone())))
            .collect();
        for (key, lines) in others {
            objects.others.entry(key).or_default().extend(lines);
        }
    }
    objects
}

/// What may lead to any function of the file: the file itself, or an object
/// whose other members are not followed.
const LEADS_ANYWHERE: [&str; 7] = [
    "require",
    "module",
    "exports",
    "this",
    "globalThis",
    "eval",
    "arguments",
];

/// The names that code reads, members included. A type names nothing that runs.
#[derive(Default)]
struct Reads(BTreeSet<String>);

impl<'a> Visit<'a> for Reads {
    fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
        self.0.insert(id.name.to_string());
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.0.insert(member.property.name.to_string());
        walk::walk_static_member_expression(self, member);
    }

    fn visit_ts_type_query(&mut self, _: &TSTypeQuery<'a>) {}

    fn visit_this_expression(&mut self, _: &ThisExpression) {
        self.0.insert("this".to_string());
    }

    fn visit_import_expression(&mut self, import: &ImportExpression<'a>) {
        self.0.insert("require".to_string());
        walk::walk_import_expression(self, import);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        // `this` is an object of the class, whose members are all read here.
        let mut inside = Self::default();
        walk::walk_class(&mut inside, class);
        inside.0.remove("this");
        self.0.extend(inside.0);
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        let mut inside = Self::default();
        walk::walk_function(&mut inside, function, flags);
        // `function run() { .. run() .. }` calls itself.
        if let Some(own) = &function.id {
            inside.0.remove(own.name.as_str());
        }
        self.0.extend(inside.0);
    }
}

/// What each function, class and variable of the file reads.
#[derive(Default)]
struct Declared(BTreeMap<String, BTreeSet<String>>);

impl Declared {
    fn note(&mut self, name: &str, reads: Reads) {
        self.0.entry(name.to_string()).or_default().extend(reads.0);
    }
}

impl<'a> Visit<'a> for Declared {
    fn visit_import_declaration(&mut self, import: &ImportDeclaration<'a>) {
        // The file may import itself, or a file that calls it back:
        // `self["run"](x)`.
        for specifier in import.specifiers.iter().flatten() {
            let mut reads = Reads::default();
            reads.0.insert("require".to_string());
            self.note(specifier.local().name.as_str(), reads);
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        if let Some(name) = &function.id {
            let mut reads = Reads::default();
            reads.visit_function(function, flags);
            self.note(name.name.as_str(), reads);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_class(&mut self, class: &Class<'a>) {
        if let Some(name) = &class.id {
            let mut reads = Reads::default();
            reads.visit_class(class);
            self.note(name.name.as_str(), reads);
        }
        walk::walk_class(self, class);
    }

    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(value) = &declarator.init {
            for name in declarator.id.get_binding_identifiers() {
                let mut reads = Reads::default();
                reads.visit_expression(value);
                self.note(name.name.as_str(), reads);
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        if let AssignmentTarget::AssignmentTargetIdentifier(name) = &assignment.left {
            let mut reads = Reads::default();
            reads.visit_expression(&assignment.right);
            self.note(name.name.as_str(), reads);
        }
        walk::walk_assignment_expression(self, assignment);
    }
}

struct Reader<'s> {
    source: &'s str,
    declared: BTreeMap<String, BTreeSet<String>>,
    objects: ModuleObjects,
    /// The exported and the local name of what the file gives another name.
    other_names: Vec<(String, String)>,
}

impl Reader<'_> {
    /// Whether `value` plainly has nothing to do with what the file calls
    /// `name`: a literal or a function that does not lead to it, or the name of
    /// such a function of the file.
    fn is_another(&self, value: &Expression<'_>, name: &str) -> bool {
        let value = value.get_inner_expression();
        let is_plain = match value {
            Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_) => true,
            Expression::Identifier(id) => self.declared.contains_key(id.name.as_str()),
            _ => value.is_literal(),
        };
        if !is_plain {
            return false;
        }
        let mut reads = Reads::default();
        reads.visit_expression(value);
        let mut open: Vec<String> = reads.0.into_iter().collect();
        let mut seen = BTreeSet::new();
        while let Some(read) = open.pop() {
            if read == name || LEADS_ANYWHERE.contains(&read.as_str()) {
                return false;
            }
            if let Some(further) = self.declared.get(&read)
                && seen.insert(read)
            {
                open.extend(further.iter().cloned());
            }
        }
        true
    }

    fn lines(&self, span: Span) -> RangeInclusive<usize> {
        let line = |at: u32| {
            let before = self.source.get(..at as usize).unwrap_or_default();
            1 + before.matches('\n').count()
        };
        line(span.start)..=line(span.end)
    }

    fn note_key(&mut self, object: &str, name: &str, value: &Expression<'_>, stays: bool) {
        let key = (object.to_string(), name.to_string());
        if stays && self.is_another(value, name) {
            let lines = self.lines(value.span());
            self.objects.others.entry(key).or_default().push(lines);
        } else {
            self.objects.own.insert(key);
        }
    }

    fn note(&mut self, name: &str, value: &Expression<'_>) {
        match value.get_inner_expression() {
            Expression::ObjectExpression(object) => self.note_object(name, object),
            // `Object.freeze({ run })`
            Expression::CallExpression(call) => {
                if let [Argument::ObjectExpression(object)] = call.arguments.as_slice() {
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
        let last_spread = object
            .properties
            .iter()
            .rposition(ObjectPropertyKind::is_spread);
        for (at, property) in object.properties.iter().enumerate() {
            if let ObjectPropertyKind::ObjectProperty(property) = property
                && let Some(key) = property.key.static_name()
            {
                // `{ run: () => 2, ...api }`: the later one wins.
                let stays = last_spread.is_none_or(|spread| spread < at)
                    && property.kind == PropertyKind::Init;
                self.note_key(name, &key, &property.value, stays);
            }
        }
    }
}

impl<'a> Visit<'a> for Reader<'_> {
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

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        match &assignment.left {
            AssignmentTarget::StaticMemberExpression(member) => {
                let key = member.property.name.as_str();
                // `api.run = run`, `exports.api.run = run`
                let object = match &member.object {
                    Expression::Identifier(object) => Some(object.name.as_str()),
                    Expression::StaticMemberExpression(object) => {
                        Some(object.property.name.as_str())
                    }
                    _ => None,
                };
                if let Some(object) = object {
                    self.note_key(object, key, &assignment.right, true);
                }
                // `exports.api = { run }`
                self.note(key, &assignment.right);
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
        if let ExportDefaultDeclarationKind::FunctionDeclaration(function) = &export.declaration
            && let Some(body) = &function.body
        {
            self.note_returned("default", body);
        }
        walk::walk_export_default_declaration(self, export);
    }
}

#[cfg(test)]
#[path = "module_objects_tests.rs"]
mod tests;
