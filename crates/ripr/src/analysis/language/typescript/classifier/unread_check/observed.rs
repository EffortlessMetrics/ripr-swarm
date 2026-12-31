//! What an assertion of a test reads, followed through the test's own locals
//! (#17571).
//!
//! An unread check says something about a change only when it may see the
//! changed function: its call, a value bound from it, something the test
//! handed to it, or a page rendered with it. A check of anything else in the
//! same test leaves the finding as it is. The reading is by name, not by
//! type, and leans to "may see it" for a name the test does not bind.

use super::super::super::parse::parse_on_worker;
use super::super::super::related_tests::import_source_matches_owner;
use super::super::super::source_type_for;
use super::super::super::types::{
    TypeScriptAssertion, TypeScriptImport, TypeScriptOwner, TypeScriptRelatedCandidate,
    TypeScriptRelationKind, TypeScriptTest,
};
use super::{TsAliasMap, ts_references_identifier};
use crate::domain::OwnerKind;
use oxc_ast::ast::{
    Argument, ArrayExpressionElement, AssignmentExpression, BindingPattern, CallExpression,
    Expression, Function, IdentifierReference, JSXAttributeItem, JSXAttributeValue, JSXElement,
    JSXElementName, JSXOpeningElement, NewExpression, ObjectPropertyKind, PropertyKey,
    StaticMemberExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_parser::Parser;
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;
use std::collections::BTreeSet;
use std::path::Path;

const QUERY_VERBS: &[&str] = &[
    "getBy",
    "getAllBy",
    "queryBy",
    "queryAllBy",
    "findBy",
    "findAllBy",
];

/// What Testing Library looks up. `getById` or `findByEmail` is a project's
/// own lookup.
const QUERY_SUBJECTS: &[&str] = &[
    "Role",
    "LabelText",
    "PlaceholderText",
    "Text",
    "DisplayValue",
    "AltText",
    "Title",
    "TestId",
];

/// Names that hold no result of the test.
const INERT_GLOBALS: &[&str] = &[
    "Array",
    "BigInt",
    "Boolean",
    "Date",
    "Error",
    "Infinity",
    "JSON",
    "Map",
    "Math",
    "NaN",
    "Number",
    "Object",
    "Promise",
    "RegExp",
    "Set",
    "String",
    "Symbol",
    "console",
    "expect",
    "jest",
    "undefined",
    "vi",
];

fn is_page_query(name: &str) -> bool {
    QUERY_VERBS.iter().any(|verb| {
        name.strip_prefix(verb)
            .is_some_and(|rest| QUERY_SUBJECTS.contains(&rest))
    })
}

/// The names an expression uses.
#[derive(Clone, Debug, Default)]
struct Reads {
    names: BTreeSet<String>,
    /// Names called as they are, such as `total` in `total(2)`.
    called: BTreeSet<String>,
    /// Names used in another way than being called.
    values: BTreeSet<String>,
    members: BTreeSet<String>,
    renders: bool,
}

/// A page query at the root of an expression: `screen.getByText("Paid")`, or
/// `screen.getByText("Paid").textContent`.
#[derive(Clone, Debug)]
struct Query {
    name: String,
    /// The literal text or accessible name it looks for.
    text: Option<String>,
}

/// A value the body gives to a name.
#[derive(Clone, Debug)]
struct Binding {
    names: Vec<String>,
    at: usize,
    reads: Reads,
    /// Names the value holds directly, such as `onPick` in `{ onPick }`.
    holds: Vec<String>,
    query: Option<Query>,
    scalar: bool,
    /// A call that may add to a value the name already has.
    adds: bool,
}

/// One `expect(...)` call with the reads of its argument and of its matcher.
#[derive(Clone, Debug)]
pub(super) struct Observed {
    source: String,
    at: usize,
    reads: Reads,
    query: Option<Query>,
    /// The name the observed expression starts with.
    root: Option<String>,
}

impl Observed {
    pub(super) fn queried_text(&self) -> Option<&str> {
        self.query.as_ref()?.text.as_deref()
    }
}

/// A related test's body, read against one owner.
pub(super) struct TestBody<'a> {
    test: &'a TypeScriptTest,
    owner: &'a TypeScriptOwner,
    /// Every name the test may reach the owner by.
    owner_names: BTreeSet<String>,
    /// The same with the exports of the owner's module that call it, such as
    /// a component beside the changed helper.
    entry_names: BTreeSet<String>,
    facts: BodyFacts,
}

impl<'a> TestBody<'a> {
    pub(super) fn read(
        owner: &'a TypeScriptOwner,
        candidate: &TypeScriptRelatedCandidate<'a>,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Option<Self> {
        let test = candidate.test;
        let entry_names = owner_names(owner, test, true, alias_map, workspace_root);
        let directly = matches!(
            candidate.relation,
            TypeScriptRelationKind::DirectOwnerCall
                | TypeScriptRelationKind::ImportAliasOwnerCall
                | TypeScriptRelationKind::ImportedOwnerCall
        );
        let owner_names = if directly {
            owner_names(owner, test, false, alias_map, workspace_root)
        } else {
            entry_names.clone()
        };
        let facts = BodyFacts::read(&test.file, &test.body_text, &owner_names)?;
        Some(Self {
            test,
            owner,
            owner_names,
            entry_names,
            facts,
        })
    }

    /// The `expect(...)` call of `assertion`. One that is not in the body, as
    /// when a helper holds it, is read on its own, after everything else.
    pub(super) fn observed(&self, assertion: &TypeScriptAssertion) -> Option<Observed> {
        let observed = assertion.observed_expression.as_deref()?;
        let source = without_whitespace(observed);
        let same: Vec<&Observed> = self
            .facts
            .checks
            .iter()
            .filter(|check| check.source == source)
            .collect();
        // Two checks may look at the same text and differ in the matcher.
        let place = self
            .test
            .assertions
            .iter()
            .filter(|other| {
                other
                    .observed_expression
                    .as_deref()
                    .is_some_and(|other| without_whitespace(other) == source)
            })
            .enumerate()
            .find(|(_, other)| std::ptr::eq(*other, assertion));
        let found = match place {
            Some((place, _)) if place < same.len() => same.get(place),
            _ => same.last(),
        };
        if let Some(found) = found {
            return Some((*found).clone());
        }
        let alone = format!("expect({observed}).toBe();");
        let mut facts = BodyFacts::read(&self.test.file, &alone, &self.owner_names)?;
        let mut check = facts.checks.pop()?;
        check.at = usize::MAX;
        Some(check)
    }

    /// The Testing Library query whose result `check` looks at.
    pub(super) fn page_query<'c>(&'c self, check: &'c Observed) -> Option<&'c str> {
        let query = check.query.as_ref().or_else(|| {
            let root = check.root.as_ref()?;
            self.bindings_of(root, check.at)
                .filter(|binding| !binding.adds)
                .last()?
                .query
                .as_ref()
        })?;
        // A project's own object may have a method of the same name.
        let reads = self.followed(check);
        let library = reads.renders
            || reads.names.iter().any(|name| self.is_page(name))
            || reads.called.iter().any(|name| {
                !self.is_local(name, check.at)
                    && !self.owner_names.contains(name)
                    && !INERT_GLOBALS.contains(&name.as_str())
            })
            || check
                .root
                .as_ref()
                .is_some_and(|root| self.is_unknown(root, check.at));
        library.then_some(query.name.as_str())
    }

    /// Whether `check` may see what the owner did.
    pub(super) fn may_read_owner(&self, check: &Observed) -> bool {
        let reads = self.followed(check);
        if self.names_owner(&reads) {
            return true;
        }
        let uses = &self.facts.owner_uses;
        if !uses.is_empty() && !uses.iter().any(|at| *at < check.at) {
            return false;
        }
        let handed = self.handed_over(check.at);
        reads.names.iter().any(|name| {
            if let Some(import) = self.import(name) {
                // A page shows the component; a mock or a module's state is
                // the owner's when the owner names it too.
                return (self.is_page(name) && self.shows_owner(check.at))
                    || (reads.values.contains(name)
                        && self.owner_mentions(import.imported.as_deref().unwrap_or(name)));
            }
            if self.is_local(name, check.at) {
                return handed.contains(name)
                    && !self
                        .bindings_of(name, check.at)
                        .all(|binding| binding.scalar);
            }
            if INERT_GLOBALS.contains(&name.as_str()) {
                return false;
            }
            if self.is_unknown(name, check.at) {
                return true;
            }
            // Bound outside the body, where its value is not read.
            uses.is_empty()
                || handed.contains(name)
                || self.owner_mentions(name)
                || (self.owner.owner_kind == OwnerKind::Component && reads.called.contains(name))
        })
    }

    /// Whether the page may show the owner's work at `at`: the test rendered
    /// the component, or one that calls the changed function.
    fn shows_owner(&self, at: usize) -> bool {
        self.owner.owner_kind == OwnerKind::Component
            || self.facts.owner_uses.is_empty()
            || self.facts.shown.iter().any(|(shown, name)| {
                *shown < at
                    && (self.entry_names.contains(name)
                        || self
                            .bindings_of(name, at)
                            .any(|binding| self.names_owner(&binding.reads)))
            })
    }

    fn names_owner(&self, reads: &Reads) -> bool {
        reads
            .names
            .iter()
            .chain(&reads.members)
            .any(|name| self.owner_names.contains(name))
    }

    /// The reads of `check` and of every local they lead to.
    fn followed(&self, check: &Observed) -> Reads {
        let mut all = check.reads.clone();
        let mut open: Vec<String> = all.names.iter().cloned().collect();
        while let Some(name) = open.pop() {
            for binding in self.bindings_of(&name, check.at) {
                let reads = &binding.reads;
                open.extend(reads.names.difference(&all.names).cloned());
                all.names.extend(reads.names.iter().cloned());
                all.called.extend(reads.called.iter().cloned());
                all.values.extend(reads.values.iter().cloned());
                all.members.extend(reads.members.iter().cloned());
                all.renders |= reads.renders;
            }
        }
        all
    }

    /// The names whose values the body gave to the owner before `at`.
    fn handed_over(&self, at: usize) -> BTreeSet<String> {
        let mut all = BTreeSet::new();
        let mut open: Vec<String> = self
            .facts
            .handed_over
            .iter()
            .filter(|(given, _)| *given < at)
            .flat_map(|(_, names)| names.iter().cloned())
            .collect();
        while let Some(name) = open.pop() {
            if all.insert(name.clone()) {
                open.extend(
                    self.bindings_of(&name, at)
                        .flat_map(|binding| binding.holds.iter().cloned()),
                );
            }
        }
        all
    }

    fn bindings_of<'b>(&'b self, name: &'b str, at: usize) -> impl Iterator<Item = &'b Binding> {
        self.facts
            .bindings
            .iter()
            .filter(move |binding| binding.at < at && binding.names.iter().any(|own| own == name))
    }

    fn is_local(&self, name: &str, at: usize) -> bool {
        self.bindings_of(name, at).next().is_some()
    }

    /// Neither the body, the file around it nor an import binds the name.
    fn is_unknown(&self, name: &str, at: usize) -> bool {
        !self.is_local(name, at)
            && self.import(name).is_none()
            && !INERT_GLOBALS.contains(&name)
            && !self
                .test
                .scope_bindings
                .iter()
                .any(|binding| binding.name == name)
    }

    fn import(&self, name: &str) -> Option<&TypeScriptImport> {
        self.test
            .imports_in_file
            .iter()
            .find(|import| import.local == name)
    }

    /// Whether the name is Testing Library's view of the page. A project may
    /// export it again from a module of its own.
    fn is_page(&self, name: &str) -> bool {
        self.import(name).is_some_and(|import| {
            let imported = import.imported.as_deref().unwrap_or_default();
            matches!(imported, "screen" | "within") || is_page_query(imported)
        })
    }

    fn owner_mentions(&self, name: &str) -> bool {
        self.owner
            .source_text
            .as_deref()
            .is_some_and(|source| ts_references_identifier(source, name))
    }
}

/// The names `test` may reach the owner by, `with_entries` those of the
/// exports that call it too.
fn owner_names(
    owner: &TypeScriptOwner,
    test: &TypeScriptTest,
    with_entries: bool,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> BTreeSet<String> {
    let mut names: BTreeSet<String> = BTreeSet::from([owner.name.clone()]);
    names.extend(owner.class_name.clone());
    names.extend(owner.default_object_keys.iter().cloned());
    let mut default_reaches = owner.exported_as_default || owner.class_default_export;
    if with_entries {
        for entry in &owner.module_entries {
            names.insert(entry.name.clone());
            default_reaches |= entry.exported_as_default;
        }
    }
    // Another module may export the same name as the owner's.
    let from_owner = |import: &TypeScriptImport| {
        import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
    };
    let imported_from_owner = |name: &str| {
        test.imports_in_file
            .iter()
            .any(|import| import.imported.as_deref() == Some(name) && from_owner(import))
    };
    let locals: Vec<String> = test
        .imports_in_file
        .iter()
        .filter(|import| match import.imported.as_deref() {
            Some("default") | None => default_reaches && !import.namespace && from_owner(import),
            Some(imported) => {
                names.contains(imported) && (from_owner(import) || !imported_from_owner(imported))
            }
        })
        .map(|import| import.local.clone())
        .collect();
    names.extend(locals);
    names
}

fn without_whitespace(text: &str) -> String {
    text.split_whitespace().collect()
}

#[derive(Default)]
struct BodyFacts {
    source: String,
    owner_names: BTreeSet<String>,
    bindings: Vec<Binding>,
    checks: Vec<Observed>,
    owner_uses: Vec<usize>,
    handed_over: Vec<(usize, Vec<String>)>,
    /// Components in the test's JSX and functions it passes to a call.
    shown: Vec<(usize, String)>,
}

impl BodyFacts {
    /// `None` when the body does not parse on its own.
    fn read(file: &Path, body: &str, owner_names: &BTreeSet<String>) -> Option<Self> {
        // The callback as written, in parentheses, or as a statement list.
        [
            body.to_string(),
            format!("({body})"),
            format!("async function __ripr_test_body() {{\n{body}\n}}"),
        ]
        .into_iter()
        .find_map(|source| {
            let owner_names = owner_names.clone();
            parse_on_worker(file, &source, move |file, source, allocator| {
                let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
                if parsed.panicked || !parsed.errors.is_empty() {
                    return None;
                }
                let mut facts = Self {
                    source: source.to_string(),
                    owner_names,
                    ..Self::default()
                };
                facts.visit_program(&parsed.program);
                Some(facts)
            })
            .ok()
            .flatten()
        })
    }

    fn text(&self, span: Span) -> &str {
        self.source
            .get(span.start as usize..span.end as usize)
            .unwrap_or_default()
    }

    fn is_owner(&self, name: &str) -> bool {
        self.owner_names.contains(name)
    }

    fn bind(&mut self, names: Vec<String>, at: Span, value: &Expression<'_>) {
        self.bindings.push(Binding {
            names,
            at: at.start as usize,
            reads: reads_of(value),
            holds: held(value),
            query: root_query(value).0,
            scalar: is_scalar(value),
            adds: false,
        });
    }

    /// `expect(observed).not.matcher(expected)`: the matcher call.
    fn check(&mut self, call: &CallExpression<'_>) {
        let mut callee = &call.callee;
        while let Expression::StaticMemberExpression(member) = callee {
            callee = &member.object;
        }
        let Expression::CallExpression(expect) = callee else {
            return;
        };
        let is_expect = match &expect.callee {
            Expression::Identifier(name) => name.name == "expect",
            Expression::StaticMemberExpression(member) => {
                matches!(&member.object, Expression::Identifier(name) if name.name == "expect")
            }
            _ => false,
        };
        let Some(observed) = expect.arguments.first().and_then(Argument::as_expression) else {
            return;
        };
        if !is_expect || std::ptr::eq(callee, &call.callee) {
            return;
        }
        let mut reads = ReadsVisitor::default();
        reads.visit_expression(observed);
        for argument in &call.arguments {
            reads.visit_argument(argument);
        }
        let (query, root) = root_query(observed);
        let check = Observed {
            source: without_whitespace(self.text(observed.span())),
            at: observed.span().start as usize,
            reads: reads.reads,
            query,
            root,
        };
        self.checks.push(check);
    }

    fn hand_over(&mut self, at: Span, arguments: &[Argument<'_>]) {
        let names = arguments
            .iter()
            .flat_map(|argument| match argument {
                Argument::SpreadElement(spread) => held(&spread.argument),
                other => other.as_expression().map(held).unwrap_or_default(),
            })
            .collect();
        self.handed_over.push((at.start as usize, names));
    }

    /// `rows.push(total(2))` gives `rows` more to hold.
    fn add_to_receiver(&mut self, call: &CallExpression<'_>) {
        let Expression::StaticMemberExpression(member) = &call.callee else {
            return;
        };
        let Expression::Identifier(receiver) = &member.object else {
            return;
        };
        let mut reads = ReadsVisitor::default();
        for argument in &call.arguments {
            reads.visit_argument(argument);
        }
        self.bindings.push(Binding {
            names: vec![receiver.name.to_string()],
            at: call.span.start as usize,
            reads: reads.reads,
            holds: Vec::new(),
            query: None,
            scalar: false,
            adds: true,
        });
    }
}

impl<'a> Visit<'a> for BodyFacts {
    fn visit_variable_declarator(&mut self, it: &VariableDeclarator<'a>) {
        if let Some(value) = &it.init {
            let mut names = Vec::new();
            bound_names(&it.id, &mut names);
            self.bind(names, it.span, value);
        }
        walk::walk_variable_declarator(self, it);
    }

    fn visit_assignment_expression(&mut self, it: &AssignmentExpression<'a>) {
        let mut target = ReadsVisitor::default();
        target.visit_assignment_target(&it.left);
        self.bind(target.reads.names.into_iter().collect(), it.span, &it.right);
        walk::walk_assignment_expression(self, it);
    }

    fn visit_function(&mut self, it: &Function<'a>, flags: ScopeFlags) {
        if let (Some(id), Some(body)) = (&it.id, &it.body) {
            let mut reads = ReadsVisitor::default();
            reads.visit_function_body(body);
            // A declaration holds for the whole body it stands in.
            self.bindings.push(Binding {
                names: vec![id.name.to_string()],
                at: 0,
                reads: reads.reads,
                holds: Vec::new(),
                query: None,
                scalar: false,
                adds: false,
            });
        }
        walk::walk_function(self, it, flags);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        self.check(it);
        let calls_owner = match &it.callee {
            Expression::Identifier(name) => self.is_owner(&name.name),
            Expression::StaticMemberExpression(member) => self.is_owner(&member.property.name),
            _ => false,
        };
        // `createElement(Price, { onPick })`, `renderHook(usePrice, ...)`.
        let passes_owner = it.arguments.iter().any(
            |argument| matches!(argument, Argument::Identifier(name) if self.is_owner(&name.name)),
        );
        if calls_owner || passes_owner {
            self.hand_over(it.span, &it.arguments);
        } else {
            self.add_to_receiver(it);
        }
        for argument in &it.arguments {
            if let Argument::Identifier(name) = argument {
                self.shown
                    .push((it.span.start as usize, name.name.to_string()));
            }
        }
        walk::walk_call_expression(self, it);
    }

    fn visit_new_expression(&mut self, it: &NewExpression<'a>) {
        if matches!(&it.callee, Expression::Identifier(name) if self.is_owner(&name.name)) {
            self.hand_over(it.span, &it.arguments);
        }
        walk::walk_new_expression(self, it);
    }

    fn visit_jsx_opening_element(&mut self, it: &JSXOpeningElement<'a>) {
        if matches!(&it.name, JSXElementName::IdentifierReference(name) if self.is_owner(&name.name))
        {
            let mut names = Vec::new();
            for attribute in &it.attributes {
                match attribute {
                    JSXAttributeItem::SpreadAttribute(spread) => {
                        names.extend(held(&spread.argument));
                    }
                    JSXAttributeItem::Attribute(attribute) => {
                        if let Some(JSXAttributeValue::ExpressionContainer(value)) =
                            &attribute.value
                            && let Some(value) = value.expression.as_expression()
                        {
                            names.extend(held(value));
                        }
                    }
                }
            }
            self.handed_over.push((it.span.start as usize, names));
        }
        if let JSXElementName::IdentifierReference(name) = &it.name {
            self.shown
                .push((it.span.start as usize, name.name.to_string()));
        }
        walk::walk_jsx_opening_element(self, it);
    }

    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        if self.is_owner(&it.name) {
            self.owner_uses.push(it.span.start as usize);
        }
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        if self.is_owner(&it.property.name) {
            self.owner_uses.push(it.span.start as usize);
        }
        walk::walk_static_member_expression(self, it);
    }
}

/// The local names a pattern declares.
fn bound_names(pattern: &BindingPattern<'_>, names: &mut Vec<String>) {
    match pattern {
        BindingPattern::BindingIdentifier(name) => names.push(name.name.to_string()),
        BindingPattern::ObjectPattern(object) => {
            for property in &object.properties {
                bound_names(&property.value, names);
            }
            if let Some(rest) = &object.rest {
                bound_names(&rest.argument, names);
            }
        }
        BindingPattern::ArrayPattern(array) => {
            for element in array.elements.iter().flatten() {
                bound_names(element, names);
            }
            if let Some(rest) = &array.rest {
                bound_names(&rest.argument, names);
            }
        }
        BindingPattern::AssignmentPattern(default) => bound_names(&default.left, names),
    }
}

fn reads_of(expression: &Expression<'_>) -> Reads {
    let mut visitor = ReadsVisitor::default();
    visitor.visit_expression(expression);
    visitor.reads
}

#[derive(Default)]
struct ReadsVisitor {
    reads: Reads,
}

impl<'a> Visit<'a> for ReadsVisitor {
    fn visit_identifier_reference(&mut self, it: &IdentifierReference<'a>) {
        self.reads.names.insert(it.name.to_string());
        self.reads.values.insert(it.name.to_string());
    }

    fn visit_static_member_expression(&mut self, it: &StaticMemberExpression<'a>) {
        self.reads.members.insert(it.property.name.to_string());
        walk::walk_static_member_expression(self, it);
    }

    fn visit_call_expression(&mut self, it: &CallExpression<'a>) {
        if let Expression::Identifier(name) = &it.callee {
            self.reads.names.insert(name.name.to_string());
            self.reads.called.insert(name.name.to_string());
            for argument in &it.arguments {
                self.visit_argument(argument);
            }
        } else {
            walk::walk_call_expression(self, it);
        }
    }

    fn visit_jsx_element(&mut self, it: &JSXElement<'a>) {
        self.reads.renders = true;
        walk::walk_jsx_element(self, it);
    }
}

/// The names whose values `expression` passes on: a name, the members of an
/// array or object literal, and whatever a function given along can reach.
fn held(expression: &Expression<'_>) -> Vec<String> {
    match expression.without_parentheses() {
        Expression::Identifier(name) => vec![name.name.to_string()],
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .flat_map(|element| match element {
                ArrayExpressionElement::SpreadElement(spread) => held(&spread.argument),
                other => other.as_expression().map(held).unwrap_or_default(),
            })
            .collect(),
        Expression::ObjectExpression(object) => object
            .properties
            .iter()
            .flat_map(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => held(&property.value),
                ObjectPropertyKind::SpreadProperty(spread) => held(&spread.argument),
            })
            .collect(),
        Expression::ArrowFunctionExpression(_)
        | Expression::FunctionExpression(_)
        | Expression::JSXElement(_)
        | Expression::JSXFragment(_) => reads_of(expression).names.into_iter().collect(),
        Expression::TSAsExpression(inner) => held(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => held(&inner.expression),
        Expression::TSNonNullExpression(inner) => held(&inner.expression),
        _ => Vec::new(),
    }
}

fn is_scalar(expression: &Expression<'_>) -> bool {
    match expression.without_parentheses() {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::TemplateLiteral(_) => true,
        Expression::UnaryExpression(unary) => is_scalar(&unary.argument),
        _ => false,
    }
}

/// The page query an expression starts with and the name it is rooted in.
fn root_query(expression: &Expression<'_>) -> (Option<Query>, Option<String>) {
    let mut query = None;
    let mut at = expression;
    loop {
        at = match at {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::AwaitExpression(inner) => &inner.argument,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            Expression::StaticMemberExpression(member) => &member.object,
            Expression::ComputedMemberExpression(member) => &member.object,
            Expression::CallExpression(call) => {
                let name = match &call.callee {
                    Expression::Identifier(name) => Some(name.name.as_str()),
                    Expression::StaticMemberExpression(member) => {
                        Some(member.property.name.as_str())
                    }
                    _ => None,
                };
                if let Some(name) = name.filter(|name| is_page_query(name)) {
                    query = Some(Query {
                        name: name.to_string(),
                        text: queried_text(name, &call.arguments),
                    });
                }
                &call.callee
            }
            Expression::Identifier(name) => return (query, Some(name.name.to_string())),
            _ => return (query, None),
        };
    }
}

/// The literal a query for one element looks for: the text of `getByText`,
/// the accessible name of `getByRole`.
fn queried_text(name: &str, arguments: &[Argument<'_>]) -> Option<String> {
    let literal = |argument: &Argument<'_>| match argument {
        Argument::StringLiteral(text) => Some(text.value.to_string()),
        _ => None,
    };
    match (name, arguments) {
        ("getByText" | "findByText", [text]) => literal(text),
        ("getByRole" | "findByRole", [_, Argument::ObjectExpression(options)]) => {
            options.properties.iter().find_map(|property| {
                let ObjectPropertyKind::ObjectProperty(property) = property else {
                    return None;
                };
                match (&property.key, &property.value) {
                    (PropertyKey::StaticIdentifier(key), Expression::StringLiteral(text))
                        if key.name == "name" =>
                    {
                        Some(text.value.to_string())
                    }
                    _ => None,
                }
            })
        }
        _ => None,
    }
    .filter(|text| !text.is_empty())
}
