//! An edit whose only visible effect is a member of the owner's result that
//! no related test reads (#20694).
//!
//! `makeCounter()` returns `{ state, audit, bump }`. Deleting
//! `audit.push('bump')` changes nothing but `audit`, so
//! `expect(counter.state.count).toBe(1)` passes on both versions. A React
//! hook that calls `setLocked(true)` for a `locked` it only returns is the
//! same shape, and so is an edit inside a returned closure (`bump`) no test
//! calls. The ladder reads such an edit as `exposed`, because an exact
//! assertion on a local bound to the owner's result looks like a side channel.
//!
//! This reader only withdraws credit, and only on proof. It answers when one
//! of these holds:
//!
//! - the changed line sits in a closure the owner does nothing with except
//!   return it under a key;
//! - the changed statement only writes one owner-local array, `Map`, `Set` or
//!   React state value, and the owner does nothing with that value except
//!   return it under a key.
//!
//! and, for every related test that holds an exact assertion, the test reads
//! the owner's result only through named members and never names those keys
//! ([`tested_members`]). A deleted line inside a Vue teardown callback is the
//! third form ([`EffectScope::Teardown`]): the callback runs only when a
//! component unmounts. Anything else (an escaping result, a helper from
//! another file, a name bound twice, a hook this reader does not know)
//! answers nothing, and the earlier reading stands.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use oxc_ast::ast::{
    Argument, ArrayExpressionElement, ArrowFunctionExpression, AssignmentExpression,
    BindingIdentifier, BindingPattern, CallExpression, Class, ClassElement, Declaration,
    Expression, ExpressionStatement, FormalParameters, Function, FunctionBody, IdentifierReference,
    JSXElement, MethodDefinitionKind, ObjectPropertyKind, PropertyKey, ReturnStatement,
    SimpleAssignmentTarget, Statement, StaticMemberExpression, Super, ThisExpression,
    UpdateExpression, VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::{GetSpan, Span};
use oxc_syntax::scope::ScopeFlags;

use super::parse::parse_on_worker;
use super::source_type_for;
use super::types::TypeScriptImport;

mod later_read;

use later_read::MemberUse;
pub(crate) use later_read::{LaterRead, later_read_scope, names_owner_outside_tests};

/// Methods that change their receiver and nothing else.
const RECEIVER_MUTATORS: &[&str] = &[
    "push", "unshift", "pop", "shift", "splice", "add", "set", "delete", "clear",
];

const REACT_SOURCES: &[&str] = &["react", "preact/hooks", "preact/compat"];

/// React effect hooks that run again only when a listed dependency changes.
const DEPENDENCY_EFFECTS: &[&str] = &[
    "useEffect",
    "useLayoutEffect",
    "useInsertionEffect",
    "useIsomorphicLayoutEffect",
];

const VUE_SOURCES: &[&str] = &[
    "vue",
    "@vue/runtime-core",
    "@vue/composition-api",
    "vue-demi",
];

/// Vue hooks whose callback runs only when a component or scope goes away.
const VUE_TEARDOWN_HOOKS: &[&str] = &[
    "onBeforeUnmount",
    "onUnmounted",
    "onScopeDispose",
    "onDeactivated",
];

/// Any of these in a test file may take a mounted component away, or end a
/// scope, without an unmount call.
const TOGGLE_SIGNALS: &[&str] = &[
    "setprops",
    "v-if",
    "v-for",
    "keepalive",
    "keep-alive",
    "suspense",
    "transition",
    "scope",
    "dispose",
    "? h(",
    "&& h(",
];

/// A call that takes a component away.
const TEARDOWN_SIGNALS: &[&str] = &["unmount", "destroy", "teardown", "cleanup"];

/// The changed line as the diff describes it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct ChangedText<'a> {
    /// The line's 1-based position in the current owner file. For a deleted
    /// line it is the position the line was deleted from.
    pub(crate) line: usize,
    pub(crate) text: &'a str,
    pub(crate) old: Option<&'a str>,
}

/// The owner function's place in its file.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OwnerPlace<'a> {
    pub(crate) file: &'a Path,
    pub(crate) source: &'a str,
    pub(crate) start_line: usize,
    pub(crate) end_line: usize,
    pub(crate) imports: &'a [TypeScriptImport],
}

/// Where the changed line's effect can be seen from outside the owner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum EffectScope {
    /// Inside a closure the owner only returns, under these keys.
    ReturnedClosure {
        closure: String,
        keys: BTreeSet<String>,
    },
    /// The statement only writes this owner-local value, which the owner
    /// only returns, under these keys.
    ReturnedValue {
        name: String,
        keys: BTreeSet<String>,
        /// React state: the write also renders the hook again.
        renders: bool,
    },
    /// A write to an owner-local Vue ref, seen only through a read of `key`
    /// after `runner` ran (#21299).
    LaterRead {
        name: String,
        key: String,
        runner: String,
        scope: LaterRead,
    },
    /// A deleted line inside the callback of a Vue teardown hook.
    Teardown { hook: String },
}

impl EffectScope {
    pub(crate) fn missing(&self, owner: &str) -> String {
        match self {
            Self::ReturnedClosure { closure, .. } => format!(
                "The change to `{owner}` sits inside `{closure}`, which `{owner}` only returns, and no related test with an exact assertion uses `{closure}`. The changed line never runs under those tests, so no assertion can observe it. Add a test that calls `{closure}` and asserts what it changes."
            ),
            Self::ReturnedValue { name, keys, .. } => match keys.iter().next() {
                Some(key) => format!(
                    "The changed call in `{owner}` only updates `{name}`, which `{owner}` exposes only through `{key}`, and no related test with an exact assertion reads `{key}`. Those assertions pass on both versions. Assert `{key}` on the result."
                ),
                None => format!(
                    "The changed call in `{owner}` only updates a value (`{name}`) that `{owner}` neither reads nor returns, so no assertion on its result can observe the change."
                ),
            },
            Self::LaterRead {
                name, key, runner, ..
            } => {
                let seen = if name == key {
                    String::new()
                } else {
                    format!(", which a test can see through `{key}`")
                };
                format!(
                    "The changed line in `{owner}` only writes `{name}`{seen}. No related test calls `{runner}` and then reads `{key}`, so their assertions pass on both versions. Assert `{key}` after the call to `{runner}`, from a state that the write changes."
                )
            }
            Self::Teardown { hook } => format!(
                "The change to `{owner}` deletes a line inside the callback it hands to `{hook}`, which runs only when a component unmounts, and no related test file asserts anything after an unmount. The deleted line leaves every related assertion as it was. Add a test that unmounts and asserts what the callback does."
            ),
        }
    }
}

/// Every narrow place the owner's file proves the changed line's effect stays
/// in. Each one alone is enough to withdraw credit.
pub(crate) fn effect_scopes(owner: OwnerPlace<'_>, change: ChangedText<'_>) -> Vec<EffectScope> {
    read_effect_scopes(owner, change).unwrap_or_default()
}

fn read_effect_scopes(owner: OwnerPlace<'_>, change: ChangedText<'_>) -> Option<Vec<EffectScope>> {
    if change.line <= owner.start_line || change.line > owner.end_line {
        return None;
    }
    let line_start: usize = owner
        .source
        .split_inclusive('\n')
        .take(change.line - 1)
        .map(str::len)
        .sum();
    let on_disk = owner.source.get(line_start..)?.lines().next()?.trim();
    // A line that is not at its place and has no old side was deleted there.
    let deleted = change.old.is_none() && on_disk != change.text.trim();
    if !deleted && on_disk != change.text.trim() {
        return None;
    }
    let owner_start: usize = owner
        .source
        .split_inclusive('\n')
        .take(owner.start_line - 1)
        .map(str::len)
        .sum();
    let place = Place {
        target: u32::try_from(line_start).ok()?,
        owner_start: u32::try_from(owner_start).ok()?,
        deleted,
    };
    let imported = |sources: &[&str], name: &str| {
        owner.imports.iter().any(|import| {
            sources.contains(&import.source.as_str())
                && !import.namespace
                && import.local == name
                && import.imported.as_deref() == Some(name)
        })
    };
    let teardown_hooks: Vec<String> = VUE_TEARDOWN_HOOKS
        .iter()
        .filter(|hook| imported(VUE_SOURCES, hook))
        .map(|hook| (*hook).to_string())
        .collect();
    let react = ReactNames {
        state: imported(REACT_SOURCES, "useState"),
        namespace: owner.imports.iter().any(|import| {
            REACT_SOURCES.contains(&import.source.as_str()) && import.local == "React"
        }),
    };
    let write = written_name(owner.file, change);
    parse_on_worker(owner.file, owner.source, move |file, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let owner = owner_function(&parsed.program.body, place)?;
        let body = owner.body;
        let teardown = place
            .deleted
            .then(|| teardown_callback(body, place, &teardown_hooks))
            .flatten()
            .map(|hook| EffectScope::Teardown { hook });
        let value = write
            .as_ref()
            .and_then(|write| returned_value(owner, write, react));
        Some(
            [teardown, returned_closure(body, place), value]
                .into_iter()
                .flatten()
                .collect(),
        )
    })
    .ok()
    .flatten()
}

/// Whether a test file may observe a component's teardown: it holds a toggle
/// that can remove one, or an unmount call an assertion follows in the same
/// test. The caller rules out components the file imports.
pub(crate) fn may_observe_teardown(test_file_text: &str) -> bool {
    let lower = test_file_text.to_ascii_lowercase();
    if TOGGLE_SIGNALS.iter().any(|signal| lower.contains(signal)) {
        return true;
    }
    let ends: Vec<usize> = ["it(", "test("]
        .iter()
        .flat_map(|call| lower.match_indices(call).map(|(at, _)| at))
        .filter(|at| {
            !lower[..*at].ends_with(|c: char| c.is_ascii_alphanumeric() || c == '_' || c == '$')
        })
        .collect();
    TEARDOWN_SIGNALS
        .iter()
        .flat_map(|signal| lower.match_indices(signal))
        .any(|(at, _)| {
            let end = ends
                .iter()
                .copied()
                .filter(|end| *end > at)
                .min()
                .unwrap_or(lower.len());
            let rest = &lower[at..end];
            rest.contains("expect") || rest.contains("assert")
        })
}

/// Whether `source` is a test runner or a UI library a test drives the owner
/// with. None of these calls the owner on its own.
pub(crate) fn is_test_library(source: &str) -> bool {
    super::classifier::is_test_framework_source(source)
        || REACT_SOURCES.contains(&source)
        || VUE_SOURCES.contains(&source)
        || matches!(source, "react-dom" | "@vue/test-utils")
        || source.starts_with("react-dom/")
        || source.starts_with("@testing-library/")
}

/// The name a test imports for an owner it calls as `name(..)` or, for a
/// method, as `name.method(..)`.
pub(crate) fn owner_root(owner_name: &str) -> &str {
    owner_name.split('.').next().unwrap_or(owner_name)
}

pub(crate) fn is_owner_root(owner_names: &[String], name: &str) -> bool {
    owner_names.iter().any(|owner| owner_root(owner) == name)
}

/// Whether the file names the class `holder` other than to declare or export
/// it: `def.code = ..`, `Object.assign(def, ..)`, `const alias = def`.
pub(crate) fn hands_on(source: &str, holder: &str) -> bool {
    let masked = super::classifier::ts_mask_literals_and_comments(source);
    masked.match_indices(holder).any(|(at, _)| {
        let before = &masked[..at];
        let part_of_a_name = before.ends_with(is_name_character)
            || masked[at + holder.len()..].starts_with(is_name_character);
        let before = before.trim_end();
        // `export default def.install()` runs code of the class.
        let used = masked[at + holder.len()..]
            .trim_start()
            .starts_with(['.', '(', '[', '`', '?', ',', '!']);
        let declared = (before.ends_with("class") || before.ends_with("export default")) && !used;
        let listed = before.rsplit_once('{').is_some_and(|(head, names)| {
            head.trim_end().ends_with("export") && !names.contains('}')
        });
        !part_of_a_name && !declared && !listed
    })
}

fn is_name_character(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '$'
}

/// Whether a setup hook of the test file names the owner: an instance the
/// hook built is outside the test body.
pub(crate) fn setup_hook_names(test_file_text: &str, owner_names: &[String]) -> bool {
    let masked = super::classifier::ts_mask_literals_and_comments(test_file_text);
    ["beforeEach(", "beforeAll(", "before(", "setup("]
        .iter()
        .flat_map(|hook| masked.match_indices(hook))
        .any(|(at, hook)| {
            let rest = &masked[at + hook.len()..];
            let body =
                super::classifier::balanced_close_offset(rest).map_or(rest, |end| &rest[..end]);
            owner_names
                .iter()
                .any(|name| super::classifier::ts_references_identifier(body, name))
        })
}

#[derive(Clone, Copy)]
struct Place {
    /// Offset of the start of the changed line.
    target: u32,
    owner_start: u32,
    deleted: bool,
}

impl Place {
    /// `span` opens on an earlier line than the change and closes after its
    /// start, so the whole changed line runs inside it.
    fn inside(self, span: Span) -> bool {
        span.start < self.target && self.target < span.end
    }
}

#[derive(Clone, Copy)]
struct ReactNames {
    state: bool,
    namespace: bool,
}

#[derive(Clone, Copy)]
struct OwnerFunction<'p, 'a> {
    params: &'p FormalParameters<'a>,
    body: &'p FunctionBody<'a>,
}

/// The owner as a top-level function declaration, or the function a top-level
/// `const` holds. A generator, an async function and a
/// function handed to a wrapper are not read.
fn owner_function<'p, 'a>(
    statements: &'p [Statement<'a>],
    place: Place,
) -> Option<OwnerFunction<'p, 'a>> {
    statements.iter().find_map(|statement| {
        if statement.span().end <= place.owner_start || !place.inside(statement.span()) {
            return None;
        }
        match statement {
            Statement::FunctionDeclaration(function) => plain_function(function),
            Statement::VariableDeclaration(declaration) => {
                declared_function(&declaration.declarations, place)
            }
            Statement::ExportNamedDeclaration(export) => match export.declaration.as_ref()? {
                Declaration::FunctionDeclaration(function) => plain_function(function),
                Declaration::VariableDeclaration(declaration) => {
                    declared_function(&declaration.declarations, place)
                }
                Declaration::ClassDeclaration(class) => static_method(class, place),
                _ => None,
            },
            Statement::ExportDefaultDeclaration(export) => match &export.declaration {
                oxc_ast::ast::ExportDefaultDeclarationKind::FunctionDeclaration(function) => {
                    plain_function(function)
                }
                oxc_ast::ast::ExportDefaultDeclarationKind::ClassDeclaration(class) => {
                    static_method(class, place)
                }
                _ => None,
            },
            Statement::ClassDeclaration(class) => static_method(class, place),
            _ => None,
        }
    })
}

fn plain_function<'p, 'a>(function: &'p Function<'a>) -> Option<OwnerFunction<'p, 'a>> {
    if function.generator || function.r#async {
        return None;
    }
    Some(OwnerFunction {
        params: &function.params,
        body: function.body.as_deref()?,
    })
}

fn declared_function<'p, 'a>(
    declarators: &'p [VariableDeclarator<'a>],
    place: Place,
) -> Option<OwnerFunction<'p, 'a>> {
    let [declarator] = declarators else {
        return None;
    };
    match declarator.init.as_ref()? {
        Expression::ArrowFunctionExpression(arrow)
            if !arrow.r#async && !arrow.expression && place.inside(arrow.span) =>
        {
            Some(OwnerFunction {
                params: &arrow.params,
                body: &arrow.body,
            })
        }
        Expression::FunctionExpression(function) if place.inside(function.span) => {
            plain_function(function)
        }
        _ => None,
    }
}

/// The static method around the change. A static block, a decorator and a
/// static field that uses `this` or `super` can each replace it.
fn static_method<'p, 'a>(class: &'p Class<'a>, place: Place) -> Option<OwnerFunction<'p, 'a>> {
    let members = &class.body.body;
    let may_replace = |member: &ClassElement<'_>| {
        let mut uses = ThisUse(false);
        match member {
            ClassElement::StaticBlock(_) => return true,
            ClassElement::PropertyDefinition(field) if field.r#static => {
                uses.visit_property_definition(field);
            }
            ClassElement::AccessorProperty(field) if field.r#static => {
                uses.visit_accessor_property(field);
            }
            _ => {}
        }
        uses.0 || member.has_decorator()
    };
    if !class.decorators.is_empty() || members.iter().any(may_replace) {
        return None;
    }
    members.iter().find_map(|member| match member {
        ClassElement::MethodDefinition(method)
            if method.r#static
                && method.kind == MethodDefinitionKind::Method
                && place.inside(method.span) =>
        {
            plain_function(&method.value)
        }
        _ => None,
    })
}

// ---- The changed statement ----

/// The one value a changed call statement writes.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Write {
    /// `name(args)`: a state setter, if `name` turns out to be one.
    Setter(String),
    /// `name.push(args)` and the other [`RECEIVER_MUTATORS`].
    Mutation(String),
}

/// What the changed line writes, when the new line and its old side are each
/// one call statement on the same name with arguments that compute a value.
fn written_name(file: &Path, change: ChangedText<'_>) -> Option<Write> {
    let write = line_write(file, change.text)?;
    match change.old {
        Some(old) => (line_write(file, old)? == write).then_some(write),
        None => Some(write),
    }
}

fn line_write(file: &Path, line: &str) -> Option<Write> {
    parse_on_worker(file, line, |file, source, allocator| {
        let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [Statement::ExpressionStatement(statement)] = parsed.program.body.as_slice() else {
            return None;
        };
        statement_write(statement)
    })
    .ok()
    .flatten()
}

fn statement_write(statement: &ExpressionStatement<'_>) -> Option<Write> {
    let Expression::CallExpression(call) = &statement.expression else {
        return None;
    };
    if call.optional || !call.arguments.iter().all(argument_is_value) {
        return None;
    }
    match &call.callee {
        Expression::Identifier(name) => Some(Write::Setter(name.name.to_string())),
        Expression::StaticMemberExpression(member)
            if !member.optional && RECEIVER_MUTATORS.contains(&member.property.name.as_str()) =>
        {
            match &member.object {
                Expression::Identifier(name) => Some(Write::Mutation(name.name.to_string())),
                _ => None,
            }
        }
        _ => None,
    }
}

fn argument_is_value(argument: &Argument<'_>) -> bool {
    argument.as_expression().is_some_and(|expression| {
        match expression.without_parentheses() {
            // A state updater (`(on) => !on`) that only computes.
            Expression::ArrowFunctionExpression(arrow) => {
                !arrow.r#async && arrow.get_expression().is_some_and(is_value)
            }
            other => is_value(other),
        }
    })
}

/// An expression that calls nothing, writes nothing and holds no function.
fn is_value(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::Identifier(_) => true,
        Expression::ParenthesizedExpression(inner) => is_value(&inner.expression),
        Expression::TSAsExpression(inner) => is_value(&inner.expression),
        Expression::TSSatisfiesExpression(inner) => is_value(&inner.expression),
        Expression::TSNonNullExpression(inner) => is_value(&inner.expression),
        Expression::StaticMemberExpression(member) => is_value(&member.object),
        Expression::BinaryExpression(binary) => is_value(&binary.left) && is_value(&binary.right),
        Expression::LogicalExpression(logical) => {
            is_value(&logical.left) && is_value(&logical.right)
        }
        Expression::ConditionalExpression(conditional) => {
            is_value(&conditional.test)
                && is_value(&conditional.consequent)
                && is_value(&conditional.alternate)
        }
        Expression::UnaryExpression(unary) => {
            unary.operator != oxc_syntax::operator::UnaryOperator::Delete
                && is_value(&unary.argument)
        }
        Expression::TemplateLiteral(template) => template.expressions.iter().all(is_value),
        Expression::ArrayExpression(array) => array.elements.iter().all(|element| match element {
            ArrayExpressionElement::SpreadElement(spread) => is_value(&spread.argument),
            ArrayExpressionElement::Elision(_) => true,
            other => other.as_expression().is_some_and(is_value),
        }),
        Expression::ObjectExpression(object) => {
            object.properties.iter().all(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => {
                    !property.computed
                        && property.kind == oxc_ast::ast::PropertyKind::Init
                        && is_value(&property.value)
                }
                ObjectPropertyKind::SpreadProperty(spread) => is_value(&spread.argument),
            })
        }
        _ => false,
    }
}

// ---- How the owner uses a name ----

/// Every use of one name inside the owner's body.
struct NameUses<'n> {
    name: &'n str,
    /// Uses inside this closure (its own recursion) do not count.
    own_closure: Option<Span>,
    /// The name is a state setter or a mutated receiver: such calls only
    /// write the value being tracked.
    writes: Option<&'n Write>,
    function_depth: usize,
    return_key: Option<String>,
    keys: BTreeSet<String>,
    bindings: usize,
    /// Reference spans already read as a write.
    handled: Vec<Span>,
    escapes: bool,
}

impl<'n> NameUses<'n> {
    fn new(name: &'n str) -> Self {
        Self {
            name,
            own_closure: None,
            writes: None,
            function_depth: 0,
            return_key: None,
            keys: BTreeSet::new(),
            bindings: 0,
            handled: Vec::new(),
            escapes: false,
        }
    }

    /// The keys the owner returns the name under, when that is all it does
    /// with it and the name has one binding.
    fn only_returned(mut self, body: &FunctionBody<'_>) -> Option<BTreeSet<String>> {
        self.visit_function_body(body);
        (!self.escapes && self.bindings == 1).then_some(self.keys)
    }
}

fn static_key(key: &PropertyKey<'_>) -> Option<String> {
    match key {
        PropertyKey::StaticIdentifier(name) => Some(name.name.to_string()),
        PropertyKey::StringLiteral(name) => Some(name.value.to_string()),
        _ => None,
    }
}

fn is_function(expression: &Expression<'_>) -> bool {
    matches!(
        expression.without_parentheses(),
        Expression::ArrowFunctionExpression(_) | Expression::FunctionExpression(_)
    )
}

/// Type-only layers and parentheses removed.
fn untyped<'e, 'a>(mut expression: &'e Expression<'a>) -> &'e Expression<'a> {
    loop {
        expression = match expression {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            other => return other,
        };
    }
}

impl<'a> Visit<'a> for NameUses<'_> {
    fn visit_return_statement(&mut self, statement: &ReturnStatement<'a>) {
        let object = statement.argument.as_ref().map(untyped);
        let Some(Expression::ObjectExpression(object)) = object else {
            walk::walk_return_statement(self, statement);
            return;
        };
        if self.function_depth > 0 {
            walk::walk_return_statement(self, statement);
            return;
        }
        for property in &object.properties {
            // A member the caller only gets by its key: a value, or a
            // function that runs only when the caller calls it.
            if let ObjectPropertyKind::ObjectProperty(property) = property
                && !property.computed
                && property.kind == oxc_ast::ast::PropertyKind::Init
                && (is_value(&property.value) || is_function(&property.value))
                && let Some(key) = static_key(&property.key)
            {
                self.return_key = Some(key);
                self.visit_expression(&property.value);
                self.return_key = None;
            } else {
                self.visit_object_property_kind(property);
            }
        }
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        if let Some(write) = self.writes
            && statement_write(statement).as_ref() == Some(write)
            && let Expression::CallExpression(call) = &statement.expression
        {
            match &call.callee {
                Expression::Identifier(name) => self.handled.push(name.span),
                Expression::StaticMemberExpression(member) => {
                    self.handled.push(member.object.span());
                }
                _ => {}
            }
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // A setter in a hook's dependency list never changes.
        if matches!(self.writes, Some(Write::Setter(_)))
            && let Expression::Identifier(callee) = &call.callee
            && callee.name.starts_with("use")
            && let Some(Argument::ArrayExpression(dependencies)) = call.arguments.last()
        {
            for dependency in &dependencies.elements {
                if let ArrayExpressionElement::Identifier(name) = dependency
                    && name.name == self.name
                {
                    self.handled.push(name.span);
                }
            }
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, reference: &IdentifierReference<'a>) {
        if reference.name != self.name
            || self.handled.contains(&reference.span)
            || self.own_closure.is_some_and(|closure| {
                closure.start <= reference.span.start && reference.span.end <= closure.end
            })
        {
            return;
        }
        match &self.return_key {
            Some(key) => {
                self.keys.insert(key.clone());
            }
            None => self.escapes = true,
        }
    }

    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        if identifier.name == self.name {
            self.bindings += 1;
        }
    }

    fn visit_function(&mut self, function: &Function<'a>, flags: ScopeFlags) {
        self.function_depth += 1;
        walk::walk_function(self, function, flags);
        self.function_depth -= 1;
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.function_depth += 1;
        self.visit_formal_parameters(&arrow.params);
        // The parser holds an expression body as a statement, but its value
        // is returned (`() => items.push(x)`), not dropped.
        match arrow.get_expression() {
            Some(value) => self.visit_expression(value),
            None => self.visit_function_body(&arrow.body),
        }
        self.function_depth -= 1;
    }
}

// ---- A closure the owner only returns ----

/// Finds a `this`, or a `super` that hands it on.
struct ThisUse(bool);

impl<'a> Visit<'a> for ThisUse {
    fn visit_this_expression(&mut self, _this: &ThisExpression) {
        self.0 = true;
    }

    fn visit_super(&mut self, _base: &Super) {
        self.0 = true;
    }
}

fn returned_closure(body: &FunctionBody<'_>, place: Place) -> Option<EffectScope> {
    // `this.bump()` in a sibling member runs a returned member by no name
    // this reader follows.
    let mut this = ThisUse(false);
    this.visit_function_body(body);
    if this.0 {
        return None;
    }
    let named = |name: &str, span: Span| {
        let mut uses = NameUses::new(name);
        uses.own_closure = Some(span);
        let keys = uses.only_returned(body)?;
        // Never returned either: dead code, which this rule does not explain.
        (!keys.is_empty()).then(|| EffectScope::ReturnedClosure {
            closure: name.to_string(),
            keys,
        })
    };
    body.statements
        .iter()
        .filter(|statement| place.inside(statement.span()))
        .find_map(|statement| match statement {
            Statement::FunctionDeclaration(function) => {
                named(function.id.as_ref()?.name.as_str(), function.span)
            }
            Statement::VariableDeclaration(declaration) => {
                let declarator = declaration
                    .declarations
                    .iter()
                    .find(|declarator| place.inside(declarator.span))?;
                let BindingPattern::BindingIdentifier(id) = &declarator.id else {
                    return None;
                };
                let init = untyped(declarator.init.as_ref()?);
                (is_function(init) && place.inside(init.span()))
                    .then(|| named(id.name.as_str(), init.span()))
                    .flatten()
            }
            Statement::ReturnStatement(statement) => {
                let Expression::ObjectExpression(object) = untyped(statement.argument.as_ref()?)
                else {
                    return None;
                };
                object.properties.iter().find_map(|property| {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return None;
                    };
                    if property.computed
                        || property.kind != oxc_ast::ast::PropertyKind::Init
                        || !is_function(&property.value)
                        || !place.inside(property.value.span())
                    {
                        return None;
                    }
                    let key = static_key(&property.key)?;
                    Some(EffectScope::ReturnedClosure {
                        closure: key.clone(),
                        keys: BTreeSet::from([key]),
                    })
                })
            }
            _ => None,
        })
}

// ---- A value the owner only returns ----

fn returned_value(
    owner: OwnerFunction<'_, '_>,
    write: &Write,
    react: ReactNames,
) -> Option<EffectScope> {
    let body = owner.body;
    let declarators = || {
        body.statements
            .iter()
            .filter_map(|statement| match statement {
                Statement::VariableDeclaration(declaration) => Some(declaration),
                _ => None,
            })
            .flat_map(|declaration| declaration.declarations.iter())
    };
    match write {
        Write::Mutation(name) => {
            let declarator = declarators().find(
                |declarator| matches!(&declarator.id, BindingPattern::BindingIdentifier(id) if id.name == name.as_str()),
            )?;
            if !is_fresh_collection(untyped(declarator.init.as_ref()?)) {
                return None;
            }
            let mut uses = NameUses::new(name);
            uses.writes = Some(write);
            Some(EffectScope::ReturnedValue {
                name: name.clone(),
                keys: uses.only_returned(body)?,
                renders: false,
            })
        }
        Write::Setter(setter) => {
            let state = declarators().find_map(|declarator| {
                let (state, found) = state_pair(declarator, react)?;
                (found == setter).then_some(state)
            })?;
            let mut uses = NameUses::new(setter);
            uses.writes = Some(write);
            let mut keys = uses.only_returned(body)?;
            let name = match state {
                Some(state) => {
                    keys.extend(NameUses::new(state).only_returned(body)?);
                    state
                }
                None => setter.as_str(),
            };
            if !renders_the_same(owner, react) {
                return None;
            }
            Some(EffectScope::ReturnedValue {
                name: name.to_string(),
                keys,
                renders: true,
            })
        }
    }
}

/// `[]`, `[a, b]`, `new Map()`, `new Set()`: a value nothing else holds.
fn is_fresh_collection(init: &Expression<'_>) -> bool {
    match init {
        Expression::ArrayExpression(_) => is_value(init),
        Expression::NewExpression(new) => {
            new.arguments.is_empty()
                && matches!(
                    &new.callee,
                    Expression::Identifier(name)
                        if matches!(name.name.as_str(), "Map" | "Set" | "WeakMap" | "WeakSet")
                )
        }
        _ => false,
    }
}

/// The state and setter names of `const [state, setState] = useState(..)`.
fn state_pair<'p>(
    declarator: &'p VariableDeclarator<'_>,
    react: ReactNames,
) -> Option<(Option<&'p str>, &'p str)> {
    let BindingPattern::ArrayPattern(pattern) = &declarator.id else {
        return None;
    };
    let Expression::CallExpression(call) = declarator.init.as_ref()? else {
        return None;
    };
    if react_hook(call, react)? != "useState" || pattern.rest.is_some() {
        return None;
    }
    let [state, Some(BindingPattern::BindingIdentifier(setter))] = pattern.elements.as_slice()
    else {
        return None;
    };
    let state = match state {
        None => None,
        Some(BindingPattern::BindingIdentifier(state)) => Some(state.name.as_str()),
        Some(_) => return None,
    };
    Some((state, setter.name.as_str()))
}

/// The hook `call` names: a bare name, or a member of `React`.
fn react_hook<'c>(call: &'c CallExpression<'_>, react: ReactNames) -> Option<&'c str> {
    match &call.callee {
        Expression::Identifier(name) => {
            (name.name != "useState" || react.state).then_some(name.name.as_str())
        }
        Expression::StaticMemberExpression(member) => match &member.object {
            Expression::Identifier(object) if object.name == "React" && react.namespace => {
                Some(member.property.name.as_str())
            }
            _ => None,
        },
        _ => None,
    }
}

/// What the hook's body may read while it renders.
#[derive(Default)]
struct RenderNames<'p> {
    /// Its own names and parameters.
    known: BTreeSet<&'p str>,
    /// The known names that hold the same value on the next render.
    stable: BTreeSet<&'p str>,
}

impl<'p> RenderNames<'p> {
    fn keep(&mut self, name: &'p str) {
        self.known.insert(name);
        self.stable.insert(name);
    }

    /// `{ a = true, b }`: members of an argument, which the test side holds
    /// steady ([`TestedMembers::steady_renders`]).
    fn keep_members(&mut self, pattern: &'p BindingPattern<'_>) -> bool {
        let BindingPattern::ObjectPattern(object) = pattern else {
            return false;
        };
        object.rest.is_none()
            && object.properties.iter().all(|property| {
                let id = match &property.value {
                    BindingPattern::BindingIdentifier(id) => id,
                    BindingPattern::AssignmentPattern(default) if is_literal(&default.right) => {
                        let BindingPattern::BindingIdentifier(id) = &default.left else {
                            return false;
                        };
                        id
                    }
                    _ => return false,
                };
                self.keep(id.name.as_str());
                !property.computed
            })
    }

    /// Whether `value` computes from known names and reads no member.
    fn steady(&self, value: &Expression<'_>) -> bool {
        is_value(value) && reads_only(value, Some(&self.known))
    }
}

/// Whether one more render of the hook, with the same arguments, changes
/// nothing a test can see. Everything the body runs while rendering must be a
/// value of its own names, a function, or a hook that keeps what it returned:
/// an effect needs a dependency list whose members keep their identity. A
/// member read may be a ref another closure wrote, so none is allowed.
fn renders_the_same(owner: OwnerFunction<'_, '_>, react: ReactNames) -> bool {
    let mut names = RenderNames::default();
    names.keep("undefined");
    let mut params: BTreeSet<&str> = BTreeSet::new();
    if owner.params.rest.is_some() {
        return false;
    }
    for param in &owner.params.items {
        match &param.pattern {
            BindingPattern::BindingIdentifier(id) => {
                names.known.insert(id.name.as_str());
                params.insert(id.name.as_str());
            }
            pattern => {
                if !names.keep_members(pattern) {
                    return false;
                }
            }
        }
    }
    owner
        .body
        .statements
        .iter()
        .all(|statement| match statement {
            Statement::FunctionDeclaration(function) => {
                if let Some(id) = &function.id {
                    names.known.insert(id.name.as_str());
                }
                true
            }
            Statement::VariableDeclaration(declaration) => {
                declaration.declarations.iter().all(|declarator| {
                    declaration_renders_the_same(declarator, &params, &mut names, react)
                })
            }
            Statement::ExpressionStatement(statement) => {
                let Expression::CallExpression(call) = &statement.expression else {
                    return false;
                };
                let [run, Argument::ArrayExpression(dependencies)] = call.arguments.as_slice()
                else {
                    return false;
                };
                react_hook(call, react).is_some_and(|hook| DEPENDENCY_EFFECTS.contains(&hook))
                    && run.as_expression().is_some_and(is_function)
                    && dependencies.elements.iter().all(|dependency| {
                        matches!(dependency, ArrayExpressionElement::Identifier(name)
                        if names.stable.contains(name.name.as_str()))
                    })
            }
            Statement::ReturnStatement(statement) => {
                let Some(Expression::ObjectExpression(object)) =
                    statement.argument.as_ref().map(untyped)
                else {
                    return false;
                };
                object.properties.iter().all(|property| match property {
                    ObjectPropertyKind::ObjectProperty(property) => {
                        !property.computed
                            && (is_function(&property.value) || names.steady(&property.value))
                    }
                    ObjectPropertyKind::SpreadProperty(_) => false,
                })
            }
            Statement::TSTypeAliasDeclaration(_) | Statement::TSInterfaceDeclaration(_) => true,
            _ => false,
        })
}

fn declaration_renders_the_same<'p>(
    declarator: &'p VariableDeclarator<'_>,
    params: &BTreeSet<&str>,
    names: &mut RenderNames<'p>,
    react: ReactNames,
) -> bool {
    let Some(init) = declarator.init.as_ref().map(untyped) else {
        return false;
    };
    // `useState(initial)` and `useRef(initial)` read `initial` on the first
    // render only, so any plain name may feed it.
    let initial = |call: &CallExpression<'_>| {
        call.arguments
            .iter()
            .filter_map(Argument::as_expression)
            .all(|value| is_function(value) || (is_value(value) && reads_only(value, None)))
    };
    if let Some((state, setter)) = state_pair(declarator, react) {
        names.keep(setter);
        if let Some(state) = state {
            names.keep(state);
        }
        return matches!(init, Expression::CallExpression(call) if initial(call));
    }
    match (&declarator.id, init) {
        (pattern @ BindingPattern::ObjectPattern(_), Expression::Identifier(from)) => {
            params.contains(from.name.as_str()) && names.keep_members(pattern)
        }
        (BindingPattern::BindingIdentifier(id), Expression::CallExpression(call)) => {
            names.keep(id.name.as_str());
            react_hook(call, react) == Some("useRef") && initial(call)
        }
        (BindingPattern::BindingIdentifier(id), init) => {
            let same = is_function(init) || names.steady(init);
            names.known.insert(id.name.as_str());
            if is_literal(init) {
                names.keep(id.name.as_str());
            }
            same
        }
        _ => false,
    }
}

fn is_literal(expression: &Expression<'_>) -> bool {
    matches!(
        untyped(expression),
        Expression::NumericLiteral(_)
            | Expression::StringLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
            | Expression::BigIntLiteral(_)
    )
}

/// `expression` reads no member of anything, and only names in `known` when
/// given.
fn reads_only(expression: &Expression<'_>, known: Option<&BTreeSet<&str>>) -> bool {
    struct Reads<'k, 's> {
        known: Option<&'k BTreeSet<&'s str>>,
        plain: bool,
    }
    impl<'a> Visit<'a> for Reads<'_, '_> {
        fn visit_identifier_reference(&mut self, reference: &IdentifierReference<'a>) {
            self.plain &= self
                .known
                .is_none_or(|known| known.contains(reference.name.as_str()));
        }
        fn visit_static_member_expression(&mut self, _member: &StaticMemberExpression<'a>) {
            self.plain = false;
        }
    }
    let mut reads = Reads { known, plain: true };
    reads.visit_expression(expression);
    reads.plain
}

// ---- Vue teardown ----

/// The teardown hook whose inline callback holds the changed place.
fn teardown_callback(body: &FunctionBody<'_>, place: Place, hooks: &[String]) -> Option<String> {
    struct Finder<'h> {
        place: Place,
        hooks: &'h [String],
        found: Option<String>,
    }
    impl<'a> Visit<'a> for Finder<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            if let Expression::Identifier(callee) = &call.callee
                && self.hooks.iter().any(|hook| hook == callee.name.as_str())
                && let Some(callback) = call.arguments.first().and_then(Argument::as_expression)
                && is_function(callback)
                && self.place.inside(callback.span())
            {
                self.found = Some(callee.name.to_string());
            }
            walk::walk_call_expression(self, call);
        }
    }
    let mut finder = Finder {
        place,
        hooks,
        found: None,
    };
    finder.visit_function_body(body);
    finder.found
}

// ---- The test side ----

/// How one test uses the owner's result.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TestedMembers {
    /// Every member of the result the test names.
    pub(crate) keys: BTreeSet<String>,
    /// Every name the test body refers to and does not itself bind.
    pub(crate) outer_names: BTreeSet<String>,
    /// Each owner call sits in `renderHook(() => owner(..))` with arguments
    /// that stay the same on every render.
    pub(crate) steady_renders: bool,
    /// The uses of the result's members, in order. `None` when one of them
    /// cannot be placed.
    pub(crate) order: Option<Vec<MemberUse>>,
}

/// The members of the owner's result the test body names. `None` when the
/// body holds no owner call, or uses an owner call or its result in any way
/// other than a named member read: an alias, an argument, a computed read, a
/// rebinding.
pub(crate) fn tested_members(
    file: &Path,
    body_text: &str,
    owner_names: &[String],
) -> Option<TestedMembers> {
    // The callback as written (the registering call or an arrow),
    // parenthesized (`function () {}`), or as a statement list.
    let variants = [
        body_text.to_string(),
        format!("({body_text})"),
        format!("function __ripr_test_body() {{\n{body_text}\n}}"),
    ];
    let owners = owner_names.to_vec();
    for source in variants {
        let owners = owners.clone();
        let read = parse_on_worker(file, &source, move |file, source, allocator| {
            let parsed = oxc_parser::Parser::new(allocator, source, source_type_for(file)).parse();
            if parsed.panicked || !parsed.errors.is_empty() {
                return None;
            }
            let mut binder = ResultBindings {
                owners: &owners,
                calls: Vec::new(),
                roots: BTreeMap::new(),
                keys: BTreeSet::new(),
                locals: Vec::new(),
                bound: BTreeMap::new(),
                steady: true,
            };
            binder.visit_program(&parsed.program);
            let mut uses = ResultUses {
                binder: &binder,
                keys: binder.keys.clone(),
                locals: binder.locals.clone(),
                outer: BTreeSet::new(),
                handled: Vec::new(),
                refused: binder.calls.is_empty()
                    || binder
                        .roots
                        .keys()
                        .any(|root| binder.bound.get(root) != Some(&1)),
            };
            uses.visit_program(&parsed.program);
            Some((!uses.refused).then_some(TestedMembers {
                keys: uses.keys,
                order: later_read::member_order(&parsed.program, &binder, &uses.locals),
                outer_names: uses.outer,
                steady_renders: binder.steady,
            }))
        });
        match read {
            Ok(Some(members)) => return members,
            Ok(None) => continue,
            Err(_) => return None,
        }
    }
    None
}

/// Where the test binds the owner's result.
struct ResultBindings<'o> {
    owners: &'o [String],
    /// Owner callee references read as a bound or discarded call.
    calls: Vec<Span>,
    /// A local that holds the result, or a render handle: the member path
    /// from it to the result (`["current"]` for `const { result }`).
    roots: BTreeMap<String, &'static [&'static str]>,
    keys: BTreeSet<String>,
    /// Members a destructuring binds, each with its local name.
    locals: Vec<(String, String)>,
    /// How often the body binds each name.
    bound: BTreeMap<String, usize>,
    steady: bool,
}

enum OwnerCall {
    Direct,
    Rendered { steady: bool },
}

impl ResultBindings<'_> {
    /// The owner's name, or its holder's in `holder.method`, where a call
    /// names the owner.
    fn owner_callee(&self, callee: &Expression<'_>) -> Option<Span> {
        let (root, called) = match callee {
            Expression::Identifier(name) => (name, name.name.to_string()),
            Expression::StaticMemberExpression(member) if !member.optional => {
                let Expression::Identifier(holder) = &member.object else {
                    return None;
                };
                (holder, format!("{}.{}", holder.name, member.property.name))
            }
            _ => return None,
        };
        self.owners.contains(&called).then_some(root.span)
    }

    /// `owner(..)`, or `renderHook(() => owner(..), ..)`.
    fn owner_call(&self, expression: &Expression<'_>) -> Option<(Span, OwnerCall)> {
        let Expression::CallExpression(call) = untyped(expression) else {
            return None;
        };
        if let Some(span) = self.owner_callee(&call.callee) {
            return Some((span, OwnerCall::Direct));
        }
        let Expression::Identifier(callee) = &call.callee else {
            return None;
        };
        if callee.name != "renderHook" {
            return None;
        }
        let Some(Argument::ArrowFunctionExpression(render)) = call.arguments.first() else {
            return None;
        };
        let Expression::CallExpression(rendered) = untyped(render.get_expression()?) else {
            return None;
        };
        let owner = self.owner_callee(&rendered.callee)?;
        // Arguments the render builds again each time (`{ a: [] }`) are new
        // values on every render; one flat object of plain values is not.
        let plain = |value: &Expression<'_>| {
            is_literal(value) || matches!(untyped(value), Expression::Identifier(_))
        };
        let steady = render.params.items.is_empty()
            && rendered.arguments.iter().all(|argument| {
                match argument.as_expression().map(untyped) {
                    Some(Expression::ObjectExpression(object)) => {
                        object.properties.iter().all(|property| match property {
                            ObjectPropertyKind::ObjectProperty(property) => {
                                !property.computed && plain(&property.value)
                            }
                            ObjectPropertyKind::SpreadProperty(_) => false,
                        })
                    }
                    Some(value) => is_literal(value),
                    None => false,
                }
            });
        Some((owner, OwnerCall::Rendered { steady }))
    }

    /// The plain `{ key: local }` entries of a destructuring pattern.
    fn plain_entries<'p>(pattern: &'p BindingPattern<'_>) -> Option<Vec<(String, &'p str)>> {
        let BindingPattern::ObjectPattern(object) = pattern else {
            return None;
        };
        if object.rest.is_some() {
            return None;
        }
        object
            .properties
            .iter()
            .map(|property| {
                let BindingPattern::BindingIdentifier(local) = &property.value else {
                    return None;
                };
                if property.computed {
                    return None;
                }
                Some((static_key(&property.key)?, local.name.as_str()))
            })
            .collect()
    }
}

impl<'a> Visit<'a> for ResultBindings<'_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some((span, call)) = declarator
            .init
            .as_ref()
            .and_then(|init| self.owner_call(init))
        {
            let entries = Self::plain_entries(&declarator.id);
            let read = match (&declarator.id, &call) {
                (BindingPattern::BindingIdentifier(local), OwnerCall::Direct) => {
                    self.roots.insert(local.name.to_string(), &[]);
                    true
                }
                (BindingPattern::BindingIdentifier(local), OwnerCall::Rendered { .. }) => {
                    self.roots
                        .insert(local.name.to_string(), &["result", "current"]);
                    true
                }
                (_, OwnerCall::Direct) => entries.is_some_and(|entries| {
                    for (key, local) in entries {
                        self.keys.insert(key.clone());
                        self.locals.push((key, local.to_string()));
                    }
                    true
                }),
                (_, OwnerCall::Rendered { .. }) => entries.is_some_and(|entries| {
                    for (key, local) in entries {
                        if key == "result" {
                            self.roots.insert(local.to_string(), &["current"]);
                        }
                    }
                    true
                }),
            };
            if read {
                self.calls.push(span);
            }
            self.steady &= matches!(call, OwnerCall::Rendered { steady: true });
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_expression_statement(&mut self, statement: &ExpressionStatement<'a>) {
        if let Some((span, call)) = self.owner_call(&statement.expression) {
            self.calls.push(span);
            self.steady &= matches!(call, OwnerCall::Rendered { steady: true });
        }
        walk::walk_expression_statement(self, statement);
    }

    fn visit_arrow_function_expression(&mut self, arrow: &ArrowFunctionExpression<'a>) {
        self.visit_formal_parameters(&arrow.params);
        // An expression body returns its value: `() => owner(..)` hands the
        // result on, unlike the statement `owner(..);`.
        match arrow.get_expression() {
            Some(value) => self.visit_expression(value),
            None => self.visit_function_body(&arrow.body),
        }
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        // `owner(..).key`
        if let Some((span, OwnerCall::Direct)) = self.owner_call(&member.object) {
            self.calls.push(span);
            self.keys.insert(member.property.name.to_string());
            self.steady = false;
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        *self.bound.entry(identifier.name.to_string()).or_default() += 1;
    }
}

/// Every use of the bound result, and every outer name the test refers to.
struct ResultUses<'b, 'o> {
    binder: &'b ResultBindings<'o>,
    keys: BTreeSet<String>,
    locals: Vec<(String, String)>,
    outer: BTreeSet<String>,
    /// Root references read as part of a member path.
    handled: Vec<Span>,
    refused: bool,
}

impl ResultUses<'_, '_> {
    /// The root local of a static member chain, and the members read from it.
    fn chain<'e>(expression: &'e Expression<'_>) -> Option<(&'e str, Span, Vec<&'e str>)> {
        match untyped(expression) {
            Expression::Identifier(root) => Some((root.name.as_str(), root.span, Vec::new())),
            Expression::StaticMemberExpression(member) => {
                let (root, span, mut path) = Self::chain(&member.object)?;
                path.push(member.property.name.as_str());
                Some((root, span, path))
            }
            _ => None,
        }
    }

    /// Whether `path` from `root` stops at the whole result.
    fn is_whole_result(&self, root: &str, path: &[&str]) -> bool {
        self.binder
            .roots
            .get(root)
            .is_some_and(|to_result| *to_result == path)
    }
}

impl<'a> Visit<'a> for ResultUses<'_, '_> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        // `const { count } = result.current`
        if let Some(init) = &declarator.init
            && let Some((root, span, path)) = Self::chain(init)
            && self.is_whole_result(root, &path)
            && let Some(entries) = ResultBindings::plain_entries(&declarator.id)
        {
            self.handled.push(span);
            for (key, local) in entries {
                self.keys.insert(key.clone());
                self.locals.push((key, local.to_string()));
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        if let Some((root, span, path)) = Self::chain(&member.object)
            && let Some(to_result) = self.binder.roots.get(root)
        {
            let key = member.property.name.as_str();
            if self.is_whole_result(root, &path) {
                self.handled.push(span);
                self.keys.insert(key.to_string());
            } else if path.is_empty() && to_result.first() == Some(&"result") && key != "result" {
                // `hook.unmount()`: the render handle, not the result.
                self.handled.push(span);
            }
        }
        walk::walk_static_member_expression(self, member);
    }

    fn visit_identifier_reference(&mut self, reference: &IdentifierReference<'a>) {
        let name = reference.name.as_str();
        if is_owner_root(self.binder.owners, name) {
            self.refused |= !self.binder.calls.contains(&reference.span);
        } else if self.binder.roots.contains_key(name) {
            self.refused |= !self.handled.contains(&reference.span);
        } else if !self.binder.bound.contains_key(name) {
            self.outer.insert(name.to_string());
        }
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        // A plain local the test writes may be an argument a later render
        // reads, or an alias of the result.
        if let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(target) = &assignment.left
        {
            self.refused |= self.binder.bound.contains_key(target.name.as_str());
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_update_expression(&mut self, update: &UpdateExpression<'a>) {
        if let SimpleAssignmentTarget::AssignmentTargetIdentifier(target) = &update.argument {
            self.refused |= self.binder.bound.contains_key(target.name.as_str());
        }
        walk::walk_update_expression(self, update);
    }

    fn visit_jsx_element(&mut self, _element: &JSXElement<'a>) {
        // A component may render the owner itself.
        self.refused = true;
    }
}
