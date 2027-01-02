//! Which calls a test makes of the functions of a whole module without their
//! names (#23066): in a loop over all of them that leaves none out, or under a
//! key whose text can be put together.
//!
//! What is not read makes no call here, so the test keeps no credit for it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use oxc_ast::ast::*;
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use crate::analysis::language::typescript::{parse::parse_on_worker, source_type_for};

mod written_arguments;

use written_arguments::Written;

/// How deep a helper may call another one, and how many texts a key may have.
const MOST_DEPTH: usize = 3;
const MOST_TEXTS: usize = 16;

/// A call of the functions of the module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) struct MemberCall {
    /// The function it calls; `None` for every one of them.
    pub(in super::super) name: Option<String>,
    /// The arguments as they are written, with the value of each name in them.
    pub(in super::super) arguments: Vec<String>,
}

/// A function of another file that is handed the module.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in super::super) struct Helper {
    pub(in super::super) module: String,
    name: String,
    place: usize,
    /// The texts of each argument it is handed, none for one not read.
    given: Vec<Vec<String>>,
}

#[derive(Default)]
pub(in super::super) struct Found {
    pub(in super::super) calls: Vec<MemberCall>,
    pub(in super::super) helpers: Vec<Helper>,
    /// Something is done with the functions that was not read, so any of them
    /// may run.
    pub(in super::super) unread: bool,
}

impl Found {
    fn unread() -> Self {
        Self {
            unread: true,
            ..Self::default()
        }
    }
}

/// The calls in `source`, which names the module by one of `names`. `only` is
/// the function to follow in a loop over all, when there is one.
pub(in super::super) fn calls_of_members(
    path: &Path,
    source: &str,
    names: &[String],
    only: Option<&str>,
) -> Found {
    let names: BTreeSet<String> = names.iter().cloned().collect();
    let only = only.map(str::to_string);
    walked(path, source, move |walk, program| {
        walk.names = names;
        walk.only = only;
        walk.visit_program(program);
    })
}

/// The calls that `helper` makes in `source`, its own file, of the functions
/// of the module it is handed.
pub(in super::super) fn calls_of_helper(
    path: &Path,
    source: &str,
    helper: &Helper,
    only: Option<&str>,
) -> Vec<MemberCall> {
    let helper = helper.clone();
    let only = only.map(str::to_string);
    walked(path, source, move |walk, _| {
        walk.only = only;
        walk.follow(&helper.name, helper.place, Handed::Module, &helper.given);
    })
    .calls
}

fn walked(
    path: &Path,
    source: &str,
    start: impl FnOnce(&mut Walk<'_, '_>, &Program<'_>) + Send + 'static,
) -> Found {
    parse_on_worker(path, source, move |path, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(path)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return Found::unread();
        }
        let program = parsed.program;
        let file = File::read(&program, source);
        let mut walk = Walk {
            file: &file,
            names: BTreeSet::new(),
            lists: BTreeMap::new(),
            texts: BTreeMap::new(),
            read: BTreeSet::new(),
            bodies: Vec::new(),
            given: BTreeMap::new(),
            only: None,
            dropped: None,
            depth: 0,
            found: Found::default(),
        };
        start(&mut walk, &program);
        walk.found
    })
    .unwrap_or_else(|_| Found::unread())
}

struct Callable<'p, 'a> {
    parameters: &'p FormalParameters<'a>,
    body: &'p FunctionBody<'a>,
    /// `(f) => f(5)` gives what the call returns.
    is_expression: bool,
}

impl<'p, 'a> Callable<'p, 'a> {
    fn expression(&self) -> Option<&'p Expression<'a>> {
        match self.body.statements.as_slice() {
            [Statement::ExpressionStatement(only)] if self.is_expression => Some(&only.expression),
            _ => None,
        }
    }
}

/// The functions and imports at the top of a file.
struct File<'p, 'a> {
    source: &'p str,
    functions: BTreeMap<&'p str, Callable<'p, 'a>>,
    /// By local name: the module, and the name there.
    imports: BTreeMap<&'p str, (&'p str, String)>,
    written: Written,
}

impl<'p, 'a> File<'p, 'a> {
    fn read(program: &'p Program<'a>, source: &'p str) -> Self {
        let mut file = Self {
            source,
            functions: BTreeMap::new(),
            imports: BTreeMap::new(),
            written: Written::read(program, source),
        };
        for statement in &program.body {
            match statement {
                Statement::ImportDeclaration(import) => {
                    for specifier in import.specifiers.iter().flatten() {
                        let ImportDeclarationSpecifier::ImportSpecifier(named) = specifier else {
                            continue;
                        };
                        let there = named.imported.name().to_string();
                        file.imports.insert(
                            named.local.name.as_str(),
                            (import.source.value.as_str(), there),
                        );
                    }
                }
                Statement::ExportNamedDeclaration(export) => {
                    if let Some(declaration) = &export.declaration {
                        file.declares(declaration);
                    }
                }
                statement => {
                    if let Some(declaration) = statement.as_declaration() {
                        file.declares(declaration);
                    }
                }
            }
        }
        file
    }

    fn declares(&mut self, declaration: &'p Declaration<'a>) {
        match declaration {
            Declaration::FunctionDeclaration(function) => {
                if let (Some(name), Some(callable)) = (&function.id, of_function(function)) {
                    self.functions.insert(name.name.as_str(), callable);
                }
            }
            Declaration::VariableDeclaration(variables) if variables.kind.is_const() => {
                for declarator in &variables.declarations {
                    if let BindingPattern::BindingIdentifier(name) = &declarator.id
                        && let Some(callable) = declarator.init.as_ref().and_then(callable)
                    {
                        self.functions.insert(name.name.as_str(), callable);
                    }
                }
            }
            _ => {}
        }
    }
}

fn of_function<'p, 'a>(function: &'p Function<'a>) -> Option<Callable<'p, 'a>> {
    Some(Callable {
        parameters: &function.params,
        body: function.body.as_ref()?,
        is_expression: false,
    })
}

fn callable<'p, 'a>(expression: &'p Expression<'a>) -> Option<Callable<'p, 'a>> {
    match plain(expression) {
        Expression::ArrowFunctionExpression(arrow) => Some(Callable {
            parameters: &arrow.params,
            body: &arrow.body,
            is_expression: arrow.expression,
        }),
        Expression::FunctionExpression(function) => of_function(function),
        _ => None,
    }
}

/// `expression` without brackets and types.
fn plain<'p, 'a>(expression: &'p Expression<'a>) -> &'p Expression<'a> {
    match expression {
        Expression::ParenthesizedExpression(inner) => plain(&inner.expression),
        Expression::TSAsExpression(inner) => plain(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => plain(&inner.expression),
        Expression::TSNonNullExpression(inner) => plain(&inner.expression),
        Expression::TSTypeAssertion(inner) => plain(&inner.expression),
        Expression::ChainExpression(inner) => match &inner.expression {
            ChainElement::TSNonNullExpression(inner) => plain(&inner.expression),
            _ => expression,
        },
        other => other,
    }
}

fn name_of<'p>(expression: &'p Expression<'_>) -> Option<&'p str> {
    match plain(expression) {
        Expression::Identifier(name) => Some(name.name.as_str()),
        _ => None,
    }
}

/// The object and the name of `object.name`.
fn member<'p, 'a>(expression: &'p Expression<'a>) -> Option<(&'p Expression<'a>, &'p str)> {
    match plain(expression) {
        Expression::StaticMemberExpression(member) => {
            Some((&member.object, member.property.name.as_str()))
        }
        _ => None,
    }
}

fn bound<'p>(pattern: &'p BindingPattern<'_>) -> Option<&'p str> {
    match pattern {
        BindingPattern::BindingIdentifier(name) => Some(name.name.as_str()),
        BindingPattern::AssignmentPattern(given) => bound(&given.left),
        _ => None,
    }
}

/// What a list or a loop variable holds of the module.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Keys,
    Values,
    Entries,
}

/// What a helper is handed.
#[derive(Clone, Copy)]
enum Handed {
    Module,
    /// One function of the module, in a loop over all.
    Member,
}

struct Walk<'w, 'a> {
    file: &'w File<'w, 'a>,
    /// The names of the module and of whole copies.
    names: BTreeSet<String>,
    /// `const keys = Object.keys(lib)`
    lists: BTreeMap<String, Kind>,
    /// The texts that a name may hold.
    texts: BTreeMap<String, Vec<String>>,
    /// Where a list, or a member under a worked out key, stands whose use is
    /// known.
    read: BTreeSet<(u32, u32)>,
    /// The bodies of the loops that were read.
    bodies: Vec<Span>,
    /// The texts of the parameters of a helper.
    given: BTreeMap<String, Vec<String>>,
    only: Option<String>,
    /// A call whose result nothing reads.
    dropped: Option<Span>,
    depth: usize,
    found: Found,
}

impl<'w, 'a> Walk<'w, 'a> {
    /// `lib`, `lib as any`, `{ ...lib }`; not `{ ...lib, inc: other }`.
    fn is_module(&self, expression: &Expression<'_>) -> bool {
        match plain(expression) {
            Expression::Identifier(name) => self.names.contains(name.name.as_str()),
            Expression::ObjectExpression(object) => {
                matches!(
                    object.properties.as_slice(),
                    [ObjectPropertyKind::SpreadProperty(spread)] if self.is_module(&spread.argument)
                )
            }
            _ => false,
        }
    }

    /// The list that `expression` makes of all members, none left out.
    fn list(&self, expression: &Expression<'_>) -> Option<Kind> {
        let call = match plain(expression) {
            Expression::Identifier(name) => return self.lists.get(name.name.as_str()).copied(),
            Expression::ArrayExpression(array) => {
                return match array.elements.as_slice() {
                    [ArrayExpressionElement::SpreadElement(spread)] => self.list(&spread.argument),
                    _ => None,
                };
            }
            Expression::CallExpression(call) => call,
            _ => return None,
        };
        let (object, method) = member(&call.callee)?;
        let first = call.arguments.first().and_then(Argument::as_expression);
        let kind = match (name_of(object), method) {
            (Some("Object"), "keys" | "getOwnPropertyNames") | (Some("Reflect"), "ownKeys") => {
                Some(Kind::Keys)
            }
            (Some("Object"), "values") => Some(Kind::Values),
            (Some("Object"), "entries") => Some(Kind::Entries),
            _ => None,
        };
        if kind.is_some() {
            return kind.filter(|_| first.is_some_and(|given| self.is_module(given)));
        }
        let kind = self.list(object)?;
        match method {
            "sort" | "toSorted" | "reverse" | "toReversed" => Some(kind),
            "filter" => {
                if first.and_then(name_of) == Some("Boolean") {
                    return Some(kind);
                }
                let filter = first.and_then(callable)?;
                let item = Item::of(
                    kind,
                    filter.parameters.items.first().map(|one| &one.pattern),
                );
                let mut chooses = Chooses::new(self, &item);
                chooses.visit_function_body(filter.body);
                let asks_the_function = chooses.asks_for_a_type || chooses.asks_the_function;
                (filter.parameters.items.len() == 1
                    && asks_the_function
                    && !chooses.answer()
                    && !chooses.calls)
                    .then_some(kind)
            }
            // `Object.keys(lib).map((key) => lib[key])`
            "map" if kind == Kind::Keys => {
                let map = first.and_then(callable)?;
                let item = Item::of(kind, map.parameters.items.first().map(|one| &one.pattern));
                match map.body.statements.as_slice() {
                    [Statement::ExpressionStatement(only)] => item
                        .is_member(self, &only.expression)
                        .then_some(Kind::Values),
                    [Statement::ReturnStatement(only)] => only
                        .argument
                        .as_ref()
                        .is_some_and(|given| item.is_member(self, given))
                        .then_some(Kind::Values),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// The texts `expression` may have, empty when one is not known.
    fn written(&self, expression: &Expression<'_>) -> Vec<String> {
        let joined = |before: Vec<String>, after: Vec<String>| -> Vec<String> {
            before
                .iter()
                .flat_map(|head| after.iter().map(move |tail| format!("{head}{tail}")))
                .take(MOST_TEXTS)
                .collect()
        };
        match plain(expression) {
            Expression::StringLiteral(text) => vec![text.value.to_string()],
            Expression::Identifier(name) => self
                .texts
                .get(name.name.as_str())
                .cloned()
                .unwrap_or_default(),
            Expression::BinaryExpression(both) if both.operator == BinaryOperator::Addition => {
                joined(self.written(&both.left), self.written(&both.right))
            }
            Expression::TemplateLiteral(template) => {
                let mut texts = vec![String::new()];
                for (at, quasi) in template.quasis.iter().enumerate() {
                    let Some(cooked) = &quasi.value.cooked else {
                        return Vec::new();
                    };
                    texts = joined(texts, vec![cooked.to_string()]);
                    if let Some(inner) = template.expressions.get(at) {
                        texts = joined(texts, self.written(inner));
                    }
                }
                texts
            }
            _ => Vec::new(),
        }
    }

    /// The texts of a list of written strings.
    fn written_items(&self, expression: &Expression<'_>) -> Option<Vec<String>> {
        let Expression::ArrayExpression(array) = plain(expression) else {
            return None;
        };
        let mut texts = Vec::new();
        for element in &array.elements {
            let written = self.written(element.as_expression()?);
            if written.is_empty() || texts.len() >= MOST_TEXTS {
                return None;
            }
            texts.extend(written);
        }
        Some(texts)
    }

    /// The texts of each argument of `call`, with the names in it replaced by
    /// their values; `key` holds the name of the function a loop is at. None
    /// for an argument with a name that is not read.
    fn texts_of_arguments(&self, call: &CallExpression<'_>, key: Option<&str>) -> Vec<Vec<String>> {
        let mut given = self.given.clone();
        if let Some(key) = key {
            let name = self.only.as_deref().unwrap_or_default();
            given.insert(key.to_string(), vec![format!("\"{name}\"")]);
        }
        call.arguments
            .iter()
            .map(|argument| self.file.written.texts(argument, self.file.source, &given))
            .collect()
    }

    /// Every list of arguments that `call` may run with, empty when one of
    /// them is not read.
    fn arguments(&self, call: &CallExpression<'_>, key: Option<&str>) -> Vec<Vec<String>> {
        let mut lists = vec![Vec::new()];
        for texts in self.texts_of_arguments(call, key) {
            lists = lists
                .iter()
                .flat_map(|before: &Vec<String>| {
                    texts.iter().map(move |text| {
                        let mut list = before.clone();
                        list.push(text.clone());
                        list
                    })
                })
                .take(MOST_TEXTS)
                .collect();
        }
        lists
    }

    /// One run over all members: `pattern` holds each of them in `visit`.
    fn over_all(
        &mut self,
        kind: Kind,
        pattern: Option<&BindingPattern<'_>>,
        span: Span,
        visit: impl FnOnce(&mut Loop<'_, 'w, 'a>),
    ) {
        self.bodies.push(span);
        let mut body = Loop {
            unread: !Item::holds_all(kind, pattern),
            item: Item::of(kind, pattern),
            walk: self,
            leaves_some_out: false,
            calls: Vec::new(),
            helpers: Vec::new(),
            in_function: 0,
            is_statement: false,
        };
        visit(&mut body);
        let (leaves_some_out, calls) = (body.leaves_some_out, body.calls);
        let (helpers, unread) = (body.helpers, body.unread);
        self.found.unread |= leaves_some_out || unread;
        if leaves_some_out {
            return;
        }
        self.found.calls.extend(calls);
        for (name, place, given) in helpers {
            self.follow(&name, place, Handed::Member, &given);
        }
    }

    fn over_all_in(&mut self, kind: Kind, function: &Callable<'_, '_>, drops: bool) {
        let pattern = function.parameters.items.first().map(|one| &one.pattern);
        // `forEach((f) => f(5))` looks at nothing `f` returns.
        let only = function.expression().filter(|_| !drops);
        self.found.unread |= function.parameters.items.len() > 2;
        self.over_all(kind, pattern, function.body.span, |body| match only {
            Some(only) => body.visit_expression(only),
            None => body.visit_function_body(function.body),
        });
    }

    /// Reads the function `name` of this file, which gets the module, or one
    /// member of it, as argument `place` of those `given`.
    fn follow(&mut self, name: &str, place: usize, handed: Handed, given: &[Vec<String>]) {
        let file = self.file;
        let Some(function) = file.functions.get(name) else {
            if let (Handed::Module, Some((module, there))) = (handed, file.imports.get(name)) {
                self.found.helpers.push(Helper {
                    module: (*module).to_string(),
                    name: there.clone(),
                    place,
                    given: given.to_vec(),
                });
            } else {
                self.found.unread = true;
            }
            return;
        };
        let Some(parameter) = function.parameters.items.get(place) else {
            self.found.unread = true;
            return;
        };
        if self.depth >= MOST_DEPTH {
            self.found.unread = true;
            return;
        }
        let handed_on = function
            .parameters
            .items
            .iter()
            .zip(given)
            .filter_map(|(one, texts)| Some((bound(&one.pattern)?.to_string(), texts.clone())))
            .collect();
        let mut inner = Walk {
            file,
            names: BTreeSet::new(),
            lists: BTreeMap::new(),
            texts: BTreeMap::new(),
            read: BTreeSet::new(),
            bodies: Vec::new(),
            given: handed_on,
            only: self.only.clone(),
            dropped: None,
            depth: self.depth + 1,
            found: Found::default(),
        };
        match handed {
            Handed::Module => {
                let Some(name) = bound(&parameter.pattern) else {
                    self.found.unread = true;
                    return;
                };
                inner.names.insert(name.to_string());
                match function.expression() {
                    Some(only) => inner.visit_expression(only),
                    None => inner.visit_function_body(function.body),
                }
            }
            Handed::Member => {
                inner.over_all(
                    Kind::Values,
                    Some(&parameter.pattern),
                    function.body.span,
                    |body| match function.expression() {
                        Some(only) => body.visit_expression(only),
                        None => body.visit_function_body(function.body),
                    },
                );
            }
        }
        self.found.calls.extend(inner.found.calls);
        self.found.helpers.extend(inner.found.helpers);
        self.found.unread |= inner.found.unread;
    }

    /// What is done with the list `expression` is known.
    fn reads(&mut self, expression: &Expression<'_>) {
        self.read.insert(place_of(expression));
    }
}

fn place_of(expression: &Expression<'_>) -> (u32, u32) {
    let span = plain(expression).span();
    (span.start, span.end)
}

impl<'a> Visit<'a> for Walk<'_, '_> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if let Some(kind) = self.list(expression) {
            // The names alone run nothing.
            self.found.unread |= kind != Kind::Keys && !self.read.contains(&place_of(expression));
            return;
        }
        if let Expression::ComputedMemberExpression(member) = plain(expression)
            && self.is_module(&member.object)
            && !matches!(plain(&member.expression), Expression::StringLiteral(_))
        {
            let span = member.span;
            let in_a_loop = self
                .bodies
                .iter()
                .any(|body| body.start <= span.start && span.end <= body.end);
            self.found.unread |= !in_a_loop && !self.read.contains(&place_of(expression));
        }
        walk::walk_expression(self, expression);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if member.property.name == "length" && self.list(&member.object).is_some() {
            return;
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        // `(m) => run(m)` returns the call, though the tree holds a statement.
        if let ([Statement::ExpressionStatement(only)], true) =
            (arrow.body.statements.as_slice(), arrow.expression)
        {
            self.visit_expression(&only.expression);
        } else {
            walk::walk_arrow_function_expression(self, arrow);
        }
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        // `Object.keys(lib).map((key) => lib[key](5));`
        let mut expression = plain(&statement.expression);
        if let Expression::AwaitExpression(awaited) = expression {
            expression = plain(&awaited.argument);
        } else if let Expression::UnaryExpression(unary) = expression {
            expression = plain(&unary.argument);
        }
        if let Expression::CallExpression(call) = expression {
            self.dropped = Some(call.span);
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_assignment_expression(&mut self, assigned: &AssignmentExpression<'a>) {
        // `keys.length = 1`
        if let AssignmentTarget::StaticMemberExpression(member) = &assigned.left
            && let Some(name) = name_of(&member.object)
        {
            self.lists.remove(name);
        }
        walk::walk_assignment_expression(self, assigned);
    }

    fn visit_variable_declarator(&mut self, declared: &VariableDeclarator<'a>) {
        if let Some(init) = &declared.init
            && let Some(name) = bound(&declared.id)
        {
            if self.is_module(init) {
                self.names.insert(name.to_string());
            } else if let Some(kind) = self.list(init) {
                self.reads(init);
                self.lists.insert(name.to_string(), kind);
            } else if declared.kind.is_const() {
                let texts = self.written(init);
                if !texts.is_empty() {
                    self.texts.insert(name.to_string(), texts);
                }
            }
        }
        walk::walk_variable_declarator(self, declared);
    }

    fn visit_for_of_statement(&mut self, each: &ForOfStatement<'a>) {
        if let Some(pattern) = declared_by(&each.left) {
            if let Some(kind) = self.list(&each.right) {
                self.reads(&each.right);
                self.over_all(kind, Some(pattern), each.body.span(), |body| {
                    body.is_statement = true;
                    body.visit_statement(&each.body);
                });
            } else if let (Some(name), Some(texts)) =
                (bound(pattern), self.written_items(&each.right))
            {
                self.texts.insert(name.to_string(), texts);
            }
        }
        walk::walk_for_of_statement(self, each);
    }

    fn visit_for_in_statement(&mut self, each: &ForInStatement<'a>) {
        if self.is_module(&each.right)
            && let Some(pattern) = declared_by(&each.left)
        {
            self.over_all(Kind::Keys, Some(pattern), each.body.span(), |body| {
                body.is_statement = true;
                body.visit_statement(&each.body);
            });
        }
        walk::walk_for_in_statement(self, each);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if says_little(call) {
            // `expect(fs.find((f) => f(5))).toBeDefined()` may say a lot, and so
            // may a function that throws by itself.
            let text = self
                .file
                .source
                .get(call.span.start as usize..call.span.end as usize);
            self.found.unread |= text.is_none_or(|text| {
                [".find", ".at(", "throw ", "assert", "||", "&&", " ? "]
                    .iter()
                    .any(|word| text.contains(word))
                    || text.matches("expect").count() > 1
            });
            return;
        }
        // `expect(Object.values(lib)).toHaveLength(2)`
        if let Some((expected, "toHaveLength")) = member(&call.callee)
            && let Expression::CallExpression(expected) = plain(expected)
            && let Some(given) = expected.arguments.first().and_then(Argument::as_expression)
            && self.list(given).is_some()
        {
            self.reads(given);
        }
        // `Object.values(lib).map((f) => f(5))`
        if let Some((object, method)) = member(&call.callee)
            && matches!(method, "map" | "forEach" | "flatMap" | "every" | "some")
            && let Some(kind) = self.list(object)
            && let Some(function) = call
                .arguments
                .first()
                .and_then(Argument::as_expression)
                .and_then(callable)
        {
            self.reads(object);
            let drops = method == "forEach" || self.dropped == Some(call.span);
            self.over_all_in(kind, &function, drops);
        }
        // `test.each(Object.keys(lib))("%s", (key) => ..)`
        if let Expression::CallExpression(table) = plain(&call.callee)
            && let Some((_, "each")) = member(&table.callee)
            && let Some(rows) = table.arguments.first().and_then(Argument::as_expression)
            && let Some(function) = call
                .arguments
                .get(1)
                .and_then(Argument::as_expression)
                .and_then(callable)
        {
            if let Some(kind) = self.list(rows) {
                self.reads(rows);
                self.over_all_in(kind, &function, true);
            } else if let (Some(name), Some(texts)) = (
                function
                    .parameters
                    .items
                    .first()
                    .and_then(|one| bound(&one.pattern)),
                self.written_items(rows),
            ) {
                self.texts.insert(name.to_string(), texts);
            }
        }
        // `keys.shift()`
        if let Some((object, method)) = member(&call.callee)
            && matches!(method, "shift" | "pop" | "splice" | "fill" | "copyWithin")
            && let Some(name) = name_of(object)
        {
            let changed = self.lists.remove(name);
            self.found.unread |= changed.is_some_and(|kind| kind != Kind::Keys);
        }
        // `runAll(lib)`
        if let Some(name) = name_of(&call.callee) {
            for (place, given) in call.arguments.iter().enumerate() {
                if given
                    .as_expression()
                    .is_some_and(|given| self.is_module(given))
                {
                    let given = self.texts_of_arguments(call, None);
                    self.follow(name, place, Handed::Module, &given);
                }
            }
        }
        // `lib["in" + "c"](5)`
        if let Expression::ComputedMemberExpression(member) = plain(&call.callee)
            && self.is_module(&member.object)
            && self.dropped != Some(call.span)
        {
            let names = self.written(&member.expression);
            if !names.is_empty() {
                self.reads(&call.callee);
            }
            let lists = self.arguments(call, None);
            self.found.unread |= lists.is_empty();
            for name in names {
                for arguments in &lists {
                    self.found.calls.push(MemberCall {
                        name: Some(name.clone()),
                        arguments: arguments.clone(),
                    });
                }
            }
        }
        walk::walk_call_expression(self, call);
    }
}

fn declared_by<'p, 'a>(left: &'p ForStatementLeft<'a>) -> Option<&'p BindingPattern<'a>> {
    let ForStatementLeft::VariableDeclaration(declaration) = left else {
        return None;
    };
    declaration.declarations.first().map(|one| &one.id)
}

/// Whether `call` is a check that hardly any result fails:
/// `expect(f(5)).toBeDefined()`, `expect(() => f(5)).not.toThrow()`,
/// `expect(f(5)).not.toBeUndefined()`.
fn says_little(call: &CallExpression<'_>) -> bool {
    member(&call.callee).is_some_and(|(object, method)| match method {
        "toBeDefined" | "toBeTypeOf" => true,
        "toThrow" | "toThrowError" | "toBeUndefined" => {
            member(object).is_some_and(|(_, word)| word == "not")
        }
        _ => false,
    })
}

/// The names of one member in a loop over all.
#[derive(Default)]
struct Item {
    key: Option<String>,
    /// Names that hold the function.
    functions: BTreeSet<String>,
}

impl Item {
    fn of(kind: Kind, pattern: Option<&BindingPattern<'_>>) -> Self {
        let mut item = Self::default();
        let name = |pattern: &BindingPattern<'_>| bound(pattern).map(str::to_string);
        match (kind, pattern) {
            (Kind::Keys, Some(pattern)) => item.key = name(pattern),
            (Kind::Values, Some(pattern)) => item.functions.extend(name(pattern)),
            (Kind::Entries, Some(BindingPattern::ArrayPattern(both))) => {
                let part = |at: usize| both.elements.get(at)?.as_ref().and_then(name);
                item.key = part(0);
                item.functions.extend(part(1));
            }
            _ => {}
        }
        item
    }

    /// Whether an item knows every name that `pattern` gives a member.
    fn holds_all(kind: Kind, pattern: Option<&BindingPattern<'_>>) -> bool {
        match (kind, pattern) {
            (_, None) => true,
            (Kind::Entries, Some(BindingPattern::ArrayPattern(both))) => {
                both.rest.is_none()
                    && both
                        .elements
                        .iter()
                        .flatten()
                        .all(|one| bound(one).is_some())
            }
            (Kind::Entries, Some(_)) => false,
            (_, Some(pattern)) => bound(pattern).is_some(),
        }
    }

    /// `f`, `lib[key]`, `Reflect.get(lib, key)`.
    fn is_member(&self, walk: &Walk<'_, '_>, expression: &Expression<'_>) -> bool {
        let is_key =
            |given: &Expression<'_>| self.key.is_some() && name_of(given) == self.key.as_deref();
        match plain(expression) {
            Expression::Identifier(name) => self.functions.contains(name.name.as_str()),
            Expression::ComputedMemberExpression(member) => {
                walk.is_module(&member.object) && is_key(&member.expression)
            }
            Expression::CallExpression(call) => {
                let argument = |at: usize| call.arguments.get(at).and_then(Argument::as_expression);
                member(&call.callee).is_some_and(|(object, method)| {
                    name_of(object) == Some("Reflect") && method == "get"
                }) && argument(0).is_some_and(|given| walk.is_module(given))
                    && argument(1).is_some_and(is_key)
            }
            _ => false,
        }
    }
}

/// Whether a condition tells members apart by their name.
struct Chooses<'l, 'w, 'a> {
    walk: &'l Walk<'w, 'a>,
    item: &'l Item,
    names_the_key: bool,
    asks_for_a_type: bool,
    calls: bool,
    /// It reads the function itself, as `filter((f) => f)` does.
    asks_the_function: bool,
}

impl<'l, 'w, 'a> Chooses<'l, 'w, 'a> {
    fn new(walk: &'l Walk<'w, 'a>, item: &'l Item) -> Self {
        Self {
            walk,
            item,
            names_the_key: false,
            asks_for_a_type: false,
            calls: false,
            asks_the_function: false,
        }
    }

    /// `typeof lib[key] === "function"` leaves out nothing that could be run.
    fn answer(&self) -> bool {
        self.names_the_key && !self.asks_for_a_type
    }
}

impl<'a> Visit<'a> for Chooses<'_, '_, '_> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        match expression {
            Expression::ComputedMemberExpression(_) | Expression::CallExpression(_)
                if self.item.is_member(self.walk, expression) =>
            {
                self.asks_the_function = true;
            }
            Expression::CallExpression(_) => {
                self.calls = true;
                walk::walk_expression(self, expression);
            }
            Expression::Identifier(name) => {
                self.asks_the_function |= self.item.functions.contains(name.name.as_str());
                self.names_the_key |= self.item.key.as_deref() == Some(name.name.as_str());
            }
            Expression::UnaryExpression(unary) if unary.operator == UnaryOperator::Typeof => {
                self.asks_for_a_type = true;
            }
            other => walk::walk_expression(self, other),
        }
    }
}

struct Loop<'l, 'w, 'a> {
    walk: &'l Walk<'w, 'a>,
    item: Item,
    leaves_some_out: bool,
    calls: Vec<MemberCall>,
    /// Functions that are handed the member, and as which argument.
    /// The member goes where it is not followed.
    unread: bool,
    helpers: Vec<(String, usize, Vec<Vec<String>>)>,
    /// How many functions inside the loop stand around this place.
    in_function: usize,
    /// The loop is a statement, so a `return` in it ends it.
    is_statement: bool,
}

impl Loop<'_, '_, '_> {
    fn condition(&mut self, test: &Expression<'_>) {
        let mut chooses = Chooses::new(self.walk, &self.item);
        chooses.visit_expression(test);
        self.leaves_some_out |= chooses.answer();
    }
}

impl<'a> Visit<'a> for Loop<'_, '_, '_> {
    fn visit_expression(&mut self, expression: &Expression<'a>) {
        if self.item.is_member(self.walk, expression) {
            self.unread = true;
            return;
        }
        if let Expression::ComputedMemberExpression(member) = plain(expression) {
            self.unread |= self.walk.is_module(&member.object)
                && !matches!(plain(&member.expression), Expression::StringLiteral(_));
        }
        walk::walk_expression(self, expression);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // `f.length` runs nothing.
        if !matches!(member.property.name.as_str(), "length" | "name")
            || !self.item.is_member(self.walk, &member.object)
        {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_variable_declarator(&mut self, declared: &VariableDeclarator<'a>) {
        if let Some(init) = &declared.init
            && let Some(name) = bound(&declared.id)
            && self.item.is_member(self.walk, init)
        {
            self.item.functions.insert(name.to_string());
            return;
        }
        walk::walk_variable_declarator(self, declared);
    }

    fn visit_if_statement(&mut self, branch: &IfStatement<'a>) {
        self.condition(&branch.test);
        walk::walk_if_statement(self, branch);
    }

    fn visit_conditional_expression(&mut self, either: &ConditionalExpression<'a>) {
        self.condition(&either.test);
        walk::walk_conditional_expression(self, either);
    }

    fn visit_logical_expression(&mut self, both: &LogicalExpression<'a>) {
        self.condition(&both.left);
        walk::walk_logical_expression(self, both);
    }

    fn visit_switch_statement(&mut self, switch: &SwitchStatement<'a>) {
        self.condition(&switch.discriminant);
        walk::walk_switch_statement(self, switch);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.in_function += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.in_function -= 1;
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.in_function += 1;
        walk::walk_function(self, function, flags);
        self.in_function -= 1;
    }

    fn visit_return_statement(&mut self, returned: &ReturnStatement<'a>) {
        // `for (const key of keys) { check(lib[key]); return; }`
        self.leaves_some_out |= self.is_statement && self.in_function == 0;
        walk::walk_return_statement(self, returned);
    }

    fn visit_break_statement(&mut self, _: &BreakStatement<'a>) {
        self.leaves_some_out = true;
    }

    fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
        // `typeof lib[key](5)` looks at the kind of the result alone.
        if unary.operator != UnaryOperator::Typeof {
            walk::walk_unary_expression(self, unary);
        }
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        // `lib[key](5);` drops the result.
        let mut expression = plain(&statement.expression);
        if let Expression::AwaitExpression(awaited) = expression {
            expression = plain(&awaited.argument);
        }
        if let Expression::CallExpression(call) = expression
            && self.item.is_member(self.walk, &call.callee)
        {
            return;
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if says_little(call) {
            return;
        }
        if self.item.is_member(self.walk, &call.callee) {
            let lists = self.walk.arguments(call, self.item.key.as_deref());
            self.unread |= lists.is_empty();
            for arguments in lists {
                self.calls.push(MemberCall {
                    name: None,
                    arguments,
                });
            }
            self.visit_arguments(&call.arguments);
            return;
        }
        let Some(name) = name_of(&call.callee) else {
            walk::walk_call_expression(self, call);
            return;
        };
        for (place, given) in call.arguments.iter().enumerate() {
            if given
                .as_expression()
                .is_some_and(|given| self.item.is_member(self.walk, given))
            {
                let given = self.walk.texts_of_arguments(call, self.item.key.as_deref());
                self.helpers.push((name.to_string(), place, given));
            } else {
                self.visit_argument(given);
            }
        }
    }
}

#[cfg(test)]
mod tests;
