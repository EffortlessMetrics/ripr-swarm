//! #17986: a focused registration (`it.only`, `describe.only`, Jest's `fit`
//! and `fdescribe`, Vitest's `{ only: true }`) makes the runner skip every
//! unfocused test of the same file.
//!
//! Jest, Vitest, mocha, AVA and Playwright run only the focused tests of a
//! file that holds one, so an unfocused test there cannot notice a change.
//! `node:test` honours `only` just under `--test-only`, so a file that
//! imports it is left alone. Inside a focused suite the runners disagree on
//! whether a plain test beside a focused one runs (Vitest runs it, Jest and
//! mocha skip it), so every test under a focused suite keeps its reading.
//! `fit` and `fdescribe` are globals: a file that binds the name itself is
//! left alone.

mod file_names;

use super::*;
use file_names::FileNames;
use oxc_ast::ast::{BindingIdentifier, BindingPattern, IdentifierReference, ObjectPropertyKind};
use oxc_ast_visit::{Visit, walk};
use std::collections::HashSet;

/// How a file's focus is written, as the condition text its unfocused tests
/// are indexed under.
pub(crate) const FOCUSED_ELSEWHERE: &str = "a `.only` registration elsewhere in this file";
const FIT_ELSEWHERE: &str = "a `fit` or `fdescribe` registration elsewhere in this file";
const ONLY_OPTION_ELSEWHERE: &str = "an `only: true` registration elsewhere in this file";

/// The words that name the focus an indexed condition stands for.
pub(crate) fn focus_named_by(condition: &str) -> Option<&'static str> {
    [
        (FOCUSED_ELSEWHERE, "`.only`"),
        (FIT_ELSEWHERE, "`fit` or `fdescribe`"),
        (ONLY_OPTION_ELSEWHERE, "`only: true`"),
    ]
    .into_iter()
    .find_map(|(text, name)| condition.contains(text).then_some(name))
}

/// The names a runner registers tests and suites through.
const ROOTS: [&str; 6] = ["test", "it", "specify", "describe", "context", "suite"];

/// Jest and Jasmine globals that register a focused test or suite.
const FOCUS_GLOBALS: [&str; 2] = ["fit", "fdescribe"];

/// `object.member`, also spelled `object["member"]`.
fn member<'e, 'a>(expression: &'e Expression<'a>) -> Option<(&'e Expression<'a>, &'e str)> {
    match expression {
        Expression::StaticMemberExpression(member) => {
            Some((&member.object, member.property.name.as_str()))
        }
        Expression::ComputedMemberExpression(member) => {
            let key = match &member.expression {
                Expression::StringLiteral(key) => key.value.as_str(),
                Expression::TemplateLiteral(key) if key.expressions.is_empty() => {
                    key.quasis.first()?.value.cooked.as_ref()?.as_str()
                }
                _ => return None,
            };
            Some((&member.object, key))
        }
        _ => None,
    }
}

/// The objects a runner global can also be read off.
const GLOBAL_OBJECTS: [&str; 4] = ["globalThis", "global", "window", "self"];

/// The name a member and call chain starts from, where it is written, and
/// whether the chain reads `only` on the way. `globalThis.test` starts at
/// `test`.
fn chain<'e>(mut current: &'e Expression<'_>) -> Option<(&'e str, u32, bool)> {
    let mut only = false;
    let mut last = None;
    loop {
        current = current.get_inner_expression();
        match current {
            Expression::CallExpression(inner) => current = &inner.callee,
            Expression::TaggedTemplateExpression(tagged) => current = &tagged.tag,
            Expression::SequenceExpression(sequence) => current = sequence.expressions.last()?,
            Expression::Identifier(root) => {
                let at = root.span.start;
                return match last {
                    Some(name)
                        if GLOBAL_OBJECTS.contains(&root.name.as_str())
                            && ROOTS.contains(&name) =>
                    {
                        Some((name, at, only))
                    }
                    _ => Some((root.name.as_str(), at, only)),
                };
            }
            Expression::ComputedMemberExpression(computed) => {
                last = member(current).map(|(_, name)| name);
                only |= last == Some("only");
                current = &computed.object;
            }
            _ => {
                let (object, name) = member(current)?;
                last = Some(name);
                only |= name == "only";
                current = object;
            }
        }
    }
}

/// The members a runner registers through: `describe.concurrent.each(..)`.
const REGISTRATION_MEMBERS: [&str; 12] = [
    "only",
    "skip",
    "todo",
    "concurrent",
    "sequential",
    "shuffle",
    "serial",
    "parallel",
    "each",
    "for",
    "fails",
    "extend",
];

/// Whether every member of `callee` is one a runner registers through, so
/// `suite.run(..)` is not read as a registration.
fn registers_by_name(mut callee: &Expression<'_>) -> bool {
    loop {
        match callee.get_inner_expression() {
            Expression::CallExpression(inner) => callee = &inner.callee,
            Expression::TaggedTemplateExpression(tagged) => callee = &tagged.tag,
            Expression::Identifier(_) => return true,
            other => {
                let Some((object, name)) = member(other) else {
                    return false;
                };
                if !(REGISTRATION_MEMBERS.contains(&name)
                    || ROOTS.contains(&name)
                    || matches!(name, "skipIf" | "runIf"))
                {
                    return false;
                }
                callee = object;
            }
        }
    }
}

/// How much an `only` value has to say before it counts.
#[derive(Clone, Copy, PartialEq)]
enum Reading {
    /// The registration surely runs: `only: true` and nothing that could
    /// override it from a spread or a condition.
    Surely,
    /// A runner registration: any value but `false`.
    Runner,
    /// A call that may or may not be a registration: a value that can be a
    /// flag, so not an array, object, string or number.
    Flag,
}

/// Whether `object` has an `only` key. A spread of a literal or of a local in
/// `focusing` counts too, except when the reading has to be sure.
fn focusing_options(
    object: &oxc_ast::ast::ObjectExpression<'_>,
    reading: Reading,
    focusing: &HashSet<String>,
) -> bool {
    object.properties.iter().any(|property| match property {
        ObjectPropertyKind::ObjectProperty(property) => {
            property.key.static_name().is_some_and(|key| key == "only")
                && match property.value.get_inner_expression() {
                    Expression::BooleanLiteral(value) => value.value,
                    Expression::ArrayExpression(_)
                    | Expression::ObjectExpression(_)
                    | Expression::StringLiteral(_)
                    | Expression::NumericLiteral(_)
                    | Expression::NullLiteral(_) => reading == Reading::Runner,
                    _ => reading != Reading::Surely,
                }
        }
        ObjectPropertyKind::SpreadProperty(spread) => {
            reading != Reading::Surely && focusing_value(&spread.argument, reading, focusing)
        }
    })
}

/// Options written inline, held in a local of `focusing`, or chosen between
/// two such by a condition.
fn focusing_value(value: &Expression<'_>, reading: Reading, focusing: &HashSet<String>) -> bool {
    match value.get_inner_expression() {
        Expression::ObjectExpression(object) => focusing_options(object, reading, focusing),
        Expression::Identifier(id) => focusing.contains(id.name.as_str()),
        Expression::ConditionalExpression(choice) => {
            focusing_value(&choice.consequent, reading, focusing)
                || focusing_value(&choice.alternate, reading, focusing)
        }
        _ => false,
    }
}

/// Whether this registration is itself focused, so its own runner runs it:
/// an `only` member, `fit` / `fdescribe`, or a literal `{ only: true }`
/// option.
pub(crate) fn call_is_focused(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    let Some((root, _, only)) = chain(&call.callee) else {
        return false;
    };
    only || FOCUS_GLOBALS.contains(&root)
        || call.arguments.iter().any(|argument| {
            matches!(argument, Argument::ObjectExpression(object)
                if focusing_options(object, Reading::Surely, &HashSet::new()))
        })
}

/// What a file says about focus. Over-reading only withholds credit from the
/// file's unfocused tests.
struct Focus<'f> {
    names: &'f FileNames,
    /// Locals holding options with an `only` key, as a runner reads them.
    options: HashSet<String>,
    /// Those whose `only` value can be a flag, as any other call reads them.
    flag_options: HashSet<String>,
    /// `fit` / `fdescribe` the file declares or imports as something else.
    own: HashSet<String>,
    /// References to `fit` / `fdescribe`, other than a call too short to
    /// register anything.
    globals: HashSet<String>,
    /// Offsets of such calls' callees: `fit(1)`.
    short_calls: HashSet<u32>,
    /// The file imports `vitest`, whose registrations read an options object.
    vitest: bool,
    /// An `only` member is read off a runner, or called to register.
    only: bool,
    /// `fit` / `fdescribe` read off the global object.
    global_fit: bool,
    /// A registration is given options that focus it.
    option: bool,
}

impl<'f> Focus<'f> {
    fn of(names: &'f FileNames) -> Self {
        Self {
            names,
            options: HashSet::new(),
            flag_options: HashSet::new(),
            own: HashSet::new(),
            globals: HashSet::new(),
            short_calls: HashSet::new(),
            vitest: false,
            only: false,
            global_fit: false,
            option: false,
        }
    }

    /// `object.only` or `object.fit`, read or called.
    fn member_read(&mut self, object: &Expression<'_>, name: &str) {
        self.only |= name == "only"
            && chain(object).is_some_and(|(root, at, _)| self.names.is_runner(root, at));
        self.global_fit |= FOCUS_GLOBALS.contains(&name)
            && matches!(object.get_inner_expression(), Expression::Identifier(id)
                if GLOBAL_OBJECTS.contains(&id.name.as_str()));
    }

    fn registration(&mut self, call: &oxc_ast::ast::CallExpression<'_>) {
        let Some((root, at, only)) = chain(&call.callee) else {
            return;
        };
        // A local object or function the file builds itself is not a runner.
        if self.names.is_own(root, at) {
            return;
        }
        let runner = self.names.is_runner(root, at);
        // A runner name counts however it is bound: imported from a local
        // module, or a parameter.
        let named = runner || ROOTS.contains(&root);
        // Any other name may hold a runner only where the file passes one
        // around, and never when it is imported: `route.only("/x", fn)`.
        if !named && (!self.names.runner_is_passed_around() || self.names.is_imported(root, at)) {
            return;
        }
        // A test or suite registration: a title and a callback.
        let registers = matches!(
            call.arguments.first(),
            Some(Argument::StringLiteral(_) | Argument::TemplateLiteral(_))
        ) && call.arguments.iter().any(|argument| {
            matches!(
                argument,
                Argument::ArrowFunctionExpression(_) | Argument::FunctionExpression(_)
            )
        });
        // `suite.only(..)` with any arguments: a runner skips the other
        // tests whatever the title and callback are, or with neither.
        self.only |= only && (named || registers);
        // Options need a title or a callback beside them. Jest and mocha
        // read none; an imported test may be an extended Vitest one.
        if call.arguments.len() < 2 || !(self.vitest || self.names.is_imported(root, at)) {
            return;
        }
        let (reading, options) = if runner || (named && registers_by_name(&call.callee)) {
            (Reading::Runner, &self.options)
        } else if named {
            // `suite.slow(..)`: only a written `only: true` says so.
            (Reading::Surely, &self.options)
        } else if registers {
            (Reading::Flag, &self.flag_options)
        } else {
            return;
        };
        self.option |= call
            .arguments
            .iter()
            .filter_map(Argument::as_expression)
            .any(|argument| focusing_value(argument, reading, options));
    }
}

impl<'a> Visit<'a> for Focus<'_> {
    fn visit_variable_declarator(&mut self, declarator: &oxc_ast::ast::VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            let from_runner =
                chain(init).is_some_and(|(root, at, _)| self.names.is_runner(root, at));
            match &declarator.id {
                BindingPattern::BindingIdentifier(local) => {
                    if let Expression::ObjectExpression(object) = init.get_inner_expression() {
                        if focusing_options(object, Reading::Runner, &self.options) {
                            self.options.insert(local.name.to_string());
                        }
                        if focusing_options(object, Reading::Flag, &self.flag_options) {
                            self.flag_options.insert(local.name.to_string());
                        }
                    }
                }
                BindingPattern::ObjectPattern(pattern) => {
                    let global = matches!(init.get_inner_expression(), Expression::Identifier(id)
                        if GLOBAL_OBJECTS.contains(&id.name.as_str()));
                    for property in &pattern.properties {
                        let Some(key) = property.key.static_name() else {
                            continue;
                        };
                        self.only |= from_runner && key == "only";
                        self.global_fit |= global && FOCUS_GLOBALS.contains(&key.as_ref());
                    }
                }
                _ => {}
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    // `test.only` read anywhere: called, or kept to be called later.
    fn visit_member_expression(&mut self, expression: &oxc_ast::ast::MemberExpression<'a>) {
        let (object, name) = match expression {
            oxc_ast::ast::MemberExpression::StaticMemberExpression(member) => {
                (&member.object, member.property.name.as_str())
            }
            oxc_ast::ast::MemberExpression::ComputedMemberExpression(member) => {
                match &member.expression {
                    Expression::StringLiteral(key) => (&member.object, key.value.as_str()),
                    Expression::TemplateLiteral(key) if key.expressions.is_empty() => (
                        &member.object,
                        key.quasis
                            .first()
                            .and_then(|quasi| quasi.value.cooked.as_ref())
                            .map_or("", |cooked| cooked.as_str()),
                    ),
                    _ => (&member.object, ""),
                }
            }
            oxc_ast::ast::MemberExpression::PrivateFieldExpression(member) => (&member.object, ""),
        };
        self.member_read(object, name);
        walk::walk_member_expression(self, expression);
    }

    // `opts.only = true`.
    fn visit_assignment_expression(&mut self, assignment: &oxc_ast::ast::AssignmentExpression<'a>) {
        if let oxc_ast::ast::AssignmentTarget::StaticMemberExpression(target) = &assignment.left
            && target.property.name == "only"
            && let Expression::Identifier(object) = &target.object
        {
            self.options.insert(object.name.to_string());
            if !matches!(
                assignment.right.get_inner_expression(),
                Expression::ArrayExpression(_)
                    | Expression::ObjectExpression(_)
                    | Expression::StringLiteral(_)
                    | Expression::NumericLiteral(_)
                    | Expression::NullLiteral(_)
                    | Expression::BooleanLiteral(_)
            ) || matches!(&assignment.right, Expression::BooleanLiteral(value) if value.value)
            {
                self.flag_options.insert(object.name.to_string());
            }
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        if call.arguments.len() < 2
            && let Expression::Identifier(callee) = &call.callee
        {
            self.short_calls.insert(callee.span.start);
        }
        self.registration(call);
        walk::walk_call_expression(self, call);
    }

    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        if FOCUS_GLOBALS.contains(&identifier.name.as_str())
            && !self.short_calls.contains(&identifier.span.start)
        {
            self.globals.insert(identifier.name.to_string());
        }
    }

    fn visit_binding_identifier(&mut self, identifier: &BindingIdentifier<'a>) {
        if FOCUS_GLOBALS.contains(&identifier.name.as_str()) {
            self.own.insert(identifier.name.to_string());
        }
    }

    // A type names nothing that runs.
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}

    fn visit_ts_type_annotation(&mut self, _: &oxc_ast::ast::TSTypeAnnotation<'a>) {}
}

/// The condition text for the file's unfocused tests, when it holds a
/// focused registration that its runner honours without a flag.
pub(crate) fn file_focus(
    program: &oxc_ast::ast::Program<'_>,
    imports: &[TypeScriptImport],
) -> Option<&'static str> {
    let loads = |source: &str| imports.iter().any(|import| import.source == source);
    if loads("node:test") || loads("test") {
        return None;
    }
    let names = FileNames::of_program(program);
    let mut focus = Focus::of(&names);
    focus.vitest = loads("vitest");
    focus.visit_program(program);
    // Jest exports its focus globals too.
    for import in imports {
        if import.source == "@jest/globals" {
            focus.own.remove(&import.local);
        }
    }
    let fit = focus.global_fit || focus.globals.difference(&focus.own).next().is_some();
    [
        (focus.only, FOCUSED_ELSEWHERE),
        (fit, FIT_ELSEWHERE),
        (focus.option, ONLY_OPTION_ELSEWHERE),
    ]
    .into_iter()
    .find_map(|(found, text)| found.then_some(text))
}
