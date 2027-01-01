//! RIPR-SPEC-0027 (#20478): `if (c) throw x;` on one line is read as its
//! braced spelling.
//!
//! When an edit keeps the guard and changes only the thrown statement, the
//! changed behavior is the throw, not the condition. Rather than teach every
//! error-path rule to look past the guard, the classifier is given a braced
//! view of the owner: the changed line holds the `throw` alone, and the guard's
//! `if (c) {` and `}` move onto the neighbouring lines, so no line number
//! changes. Every rule, including the ones that refuse a call that never
//! enters the guard, then runs exactly as for the braced form.
//!
//! The view is built only for a whitelisted shape and fails closed otherwise:
//! the diff replaces that one line of the file, the guard-entry rule can read
//! the guard, both sides are one `if` without `else` whose arm is a `throw` (bare or in a
//! one-statement block), the text before the `throw` is byte-identical, and
//! the `if` is alone on its line in a statement list of the owner. An
//! `exposed` reading of the view is kept only with [`entry_is_witnessed`],
//! which is stricter than the braced rules: see [`guard_runs_first`],
//! [`literal_throw`] and [`assertion_passes`].

use super::error_payload_guard::{
    BUILTIN_ERROR_CLASSES, plain_anchored_regex_text, plain_unanchored_regex_text,
};
use super::*;
use oxc_allocator::Allocator;
use oxc_ast::ast::{
    BinaryOperator, BindingPattern, BlockStatement, CallExpression, ClassElement, Expression,
    FormalParameters, FunctionBody, IfStatement, ImportSpecifier, LogicalOperator,
    MethodDefinitionKind, ObjectPropertyKind, PropertyKey, PropertyKind, SimpleAssignmentTarget,
    StaticMemberExpression, UnaryOperator, VariableDeclaration, VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;

mod member_call;

/// The braced reading of one changed one-line guarded throw.
pub(crate) struct BracedGuardThrow {
    /// The owner with its guard spread over three lines.
    pub(crate) owner: TypeScriptOwner,
    /// The changed line of that owner: the `throw` statement.
    pub(crate) statement: String,
    /// The `throw` statement of the removed line.
    pub(crate) old_statement: String,
}

/// A one-line guarded throw cut into the guard before the `throw` statement,
/// the statement, and what follows it (a closing brace, a `//` comment).
struct GuardThrow<'a> {
    guard: &'a str,
    statement: &'a str,
    comment: &'a str,
}

pub(crate) fn braced_guard_throw(
    owner: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    old_line_text: Option<&str>,
) -> Option<BracedGuardThrow> {
    let new_line = line_text.trim();
    let old_line = old_line_text?.trim();
    let new = guard_throw(&owner.file, new_line)?;
    let old = guard_throw(&owner.file, old_line)?;
    if new.guard != old.guard || new.statement == old.statement {
        return None;
    }
    let source = owner.source_text.as_deref()?;
    let offset = line.checked_sub(owner.source_start_line())?;
    let insertion = guard_insertion(&owner.file, source, offset, new_line, &new)?;

    let line_start: usize = source
        .split_inclusive('\n')
        .take(offset)
        .map(str::len)
        .sum();
    let line_end = line_start + source.get(line_start..)?.find('\n')?;
    let indent_len = source.get(line_start..line_end)?.len()
        - source.get(line_start..line_end)?.trim_start().len();
    let indent = source.get(line_start..line_start + indent_len)?;
    // `if (c) {` closes the previous statement's line and `}` opens the next
    // line, so the changed line keeps its number and holds the throw alone.
    let condition_end = new.guard.trim_end().trim_end_matches('{').trim_end();
    let separator = if insertion.needs_semicolon { ";" } else { "" };
    let mut view = String::with_capacity(source.len() + 16);
    view.push_str(source.get(..insertion.at)?);
    view.push_str(separator);
    view.push(' ');
    view.push_str(condition_end);
    view.push_str(" {");
    view.push_str(source.get(insertion.at..line_start)?);
    view.push_str(indent);
    view.push_str(new.statement);
    view.push_str("\n} ");
    view.push_str(source.get(line_end + 1..)?);

    // The view is for the guard-entry rule: give it only when that rule can
    // read the guard (it cannot in non-ASCII source, for one).
    super::guard_entry_guard::enclosing_conditions(&view, owner.start_line, line, new.statement)?;

    let mut owner = owner.clone();
    owner.source_text = Some(view);
    Some(BracedGuardThrow {
        owner,
        statement: new.statement.to_string(),
        old_statement: old.statement.to_string(),
    })
}

/// Whether some related error assertion proves that the changed `throw` runs,
/// escapes, and is told apart from the old one. All of these must hold:
///
/// - both throws are `throw [new] X(<string literal>)` with `X` a built-in
///   error class that neither the owner's module nor the test file binds
///   again, and exactly one of the decoded message and the class differs
///   ([`literal_throw`], [`rebinds_any`]);
/// - nothing before the guard, in parameter binding, in a statement or in a
///   condition, can throw or catch for this call ([`guard_runs_first`]);
/// - that assertion calls the owner with literals under which the guard
///   holds and no earlier exit is taken;
/// - that assertion's own payload passes on exactly one of the two throws
///   ([`assertion_passes`]);
/// - that assertion is one the runner reaches and reads with its own matcher
///   (#23033, [`FileRuns::assertion_runs`]).
///
/// The guard-entry rule only withdraws credit it can disprove, so the braced
/// view may read `exposed` only with this proof.
#[allow(
    clippy::too_many_arguments,
    reason = "the view, the changed line and the three import-resolution inputs are independent"
)]
pub(crate) fn entry_is_witnessed(
    view: &BracedGuardThrow,
    original: &TypeScriptOwner,
    line: usize,
    line_text: &str,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> bool {
    use super::guard_entry_guard::{
        CallInputs, call_enters_arm, call_excludes_arm, early_exits_before, enclosing_conditions,
        parameter_defaults, parameter_shapes,
    };
    let Some(root) = workspace_root else {
        return false;
    };
    let Some((old, new)) = witnessed_throws(root, &original.file, view) else {
        return false;
    };
    // One observable change, between classes whose first argument is the
    // message and whose `name` is the class name.
    let builtin = |class: &str| BUILTIN_ERROR_CLASSES.contains(&class);
    if !(old.own && new.own || builtin(&old.class) && builtin(&new.class))
        || (old.class == new.class) == (old.message_value == new.message_value)
    {
        return false;
    }
    // An own class is bound where it is declared; its reader checked that.
    let classes = if new.own {
        Vec::new()
    } else {
        vec![old.class.clone(), new.class.clone()]
    };
    // A CommonJS export or an `eval` in the owner's module can replace the
    // owner itself.
    if rebinds_any(
        root,
        &original.file,
        &classes,
        &["module", "exports", "eval"],
    ) {
        return false;
    }
    let Some((path, needs)) = original.source_text.as_deref().and_then(|source| {
        line.checked_sub(original.source_start_line())
            .and_then(|offset| guard_runs_first(&original.file, source, offset))
    }) else {
        return false;
    };
    let owner = &view.owner;
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let Some(conditions) = enclosing_conditions(source, owner.start_line, line, &view.statement)
    else {
        return false;
    };
    // Earlier exits are read from the owner as written: the view puts the
    // guard's head on the line above, which the exit reader would refuse.
    let Some(exits) = original
        .source_text
        .as_deref()
        .and_then(|source| early_exits_before(source, original.start_line, line, line_text))
    else {
        return false;
    };
    let shapes = if owner.params.is_empty() {
        parameter_shapes(source).map(|shapes| (shapes.names, shapes.defaults, shapes.options))
    } else {
        parameter_defaults(source, &owner.params)
            .map(|defaults| (owner.params.clone(), defaults, Vec::new()))
    };
    let Some((params, defaults, options)) = shapes else {
        return false;
    };
    let member = member_call::OwnerClass::read(root, original);
    // One read and parse of each test file, however many assertions it has.
    let mut files: HashMap<PathBuf, Option<FileRuns>> = HashMap::new();
    let mut rebinding: HashMap<PathBuf, bool> = HashMap::new();
    let mut runners: HashMap<PathBuf, bool> = HashMap::new();
    candidates.iter().any(|candidate| {
        let related = match candidate.relation {
            TypeScriptRelationKind::DirectOwnerCall
            | TypeScriptRelationKind::ImportAliasOwnerCall
            | TypeScriptRelationKind::ImportedOwnerCall
            | TypeScriptRelationKind::ReExportChainFollowed => owner.class_name.is_none(),
            TypeScriptRelationKind::ReceiverOwnerCall | TypeScriptRelationKind::ClassMethodCall => {
                member.is_some()
            }
            _ => false,
        };
        if !related {
            return false;
        }
        let test = candidate.test;
        // Through an index file only the locals whose chain ends at the owner
        // name it (#22153); the same name can come from another module.
        let names = if candidate.relation == TypeScriptRelationKind::ReExportChainFollowed {
            reexport_owner_call_locals(test, owner, reexport_index, alias_map, workspace_root)
        } else {
            ts_owner_call_names(candidate, owner, alias_map, workspace_root)
        };
        let receivers =
            unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root);
        // Jest is shown by the file's own `expect` import or by its package.
        let jest = test.imports_in_file.iter().any(|import| {
            import.source == "@jest/globals"
                && !import.namespace
                && import.local == "expect"
                && import.imported.as_deref() == Some("expect")
        }) || *runners.entry(test.file.clone()).or_insert_with(|| {
            super::package::only_jest_runs(root, &test.file, &test.imports_in_file)
        });
        // Whether `payload` passes on the old and on the new error.
        let passes = |payload: &TypeScriptErrorPayload| {
            assertion_passes(&original.file, payload, &old, jest).zip(assertion_passes(
                &original.file,
                payload,
                &new,
                jest,
            ))
        };
        let member = member
            .as_ref()
            .and_then(|class| member_call::MemberCalls::of(class, test, owner, alias_map, root));
        if owner.class_name.is_some() && member.is_none() {
            return false;
        }
        // A module mock can replace an own class.
        if new.own && !test.mocks_in_file.is_empty() {
            return false;
        }
        test.assertions
            .iter()
            .filter(|assertion| {
                assertion.oracle_kind == OracleKind::ExactErrorVariant
                    && assertion.oracle_strength == OracleStrength::Strong
            })
            .filter_map(|assertion| {
                Some((
                    assertion,
                    assertion.error_payload.as_ref()?,
                    assertion.observed_expression.as_deref()?,
                ))
            })
            .filter(|(_, payload, observed)| wrapped(path, payload.kind, observed))
            .filter(|(_, payload, _)| {
                matches!(passes(payload), Some((old, new)) if old != new)
            })
            .any(|(assertion, payload, observed)| {
                // The arguments of each owner call `observed` may be, with the
                // name that must still mean the owner at the assertion. A
                // member's replacements are refused where its calls are read
                // ([`member_call::MemberCalls`]), so it needs no name here.
                let calls: Vec<(Vec<String>, Option<&str>)> = match &member {
                    Some(member) => member
                        .arguments(observed)
                        .map(|arguments| (arguments, None))
                        .into_iter()
                        .collect(),
                    None => names
                        .iter()
                        .filter(|name| {
                            !local_identifier_declared_in_test_body(&test.body_text, name)
                        })
                        .filter_map(|name| {
                            let arguments = sole_owner_call(observed, name, &receivers)?;
                            Some((arguments, Some(*name)))
                        })
                        .collect(),
                };
                calls.iter().any(|(arguments, owner_name)| {
                    let inputs = CallInputs {
                        owner_source: source,
                        params: &params,
                        defaults: &defaults,
                        options: &options,
                        arguments,
                        test_file: &test.file,
                    };
                    arguments
                        .iter()
                        .all(|argument| is_literal_argument(&original.file, argument))
                        && needs
                            .iter()
                            .all(|need| need.holds(&original.file, arguments))
                        && call_enters_arm(&inputs, &conditions)
                        && exits.iter().all(|exit| call_excludes_arm(&inputs, exit))
                        // Last, because the first use parses the whole test file.
                        && assertion.observed_start.is_some_and(|start| {
                            files
                                .entry(test.file.clone())
                                .or_insert_with(|| FileRuns::read(root, &test.file))
                                .as_ref()
                                .and_then(|file| file.assertion_runs(test.line, start, payload.kind))
                                .is_some_and(|rebound| {
                                    rebound.iter().all(|other| Some(other.as_str()) != *owner_name)
                                })
                        })
                })
            })
            // Last, because the first use parses the whole test file.
            && !*rebinding
                .entry(test.file.clone())
                .or_insert_with(|| rebinds_any(root, &test.file, &classes, &[]))
    })
}

/// Whether `observed` gives the matcher the error: a call that is not wrapped
/// in a function throws before the matcher runs, and an `async` one only
/// rejects. An `async` owner rejects, so only a rejection matcher that is
/// handed its promise sees the error.
fn wrapped(path: ErrorPath, kind: TypeScriptErrorPayloadKind, observed: &str) -> bool {
    let observed = observed.trim_start();
    match (path, expects_rejection(kind)) {
        (ErrorPath::Throws, true) => observed.starts_with("async"),
        (ErrorPath::Throws, false) => observed.starts_with("()"),
        (ErrorPath::Rejects, rejection) => rejection && hands_promise_on(observed),
    }
}

fn expects_rejection(kind: TypeScriptErrorPayloadKind) -> bool {
    use TypeScriptErrorPayloadKind as Kind;
    matches!(
        kind,
        Kind::RejectsThrowLiteral
            | Kind::RejectsThrowObject
            | Kind::RejectsThrowRegex
            | Kind::RejectsThrowClass
            | Kind::RejectsMatchObject
            | Kind::AssertRejectsRegex
            | Kind::AssertRejectsContainsRegex
            | Kind::AssertRejectsObject
            | Kind::AvaThrowsAsyncObject
    )
}

/// Whether `payload` accepts the error `thrown`, a built-in error with a
/// literal message. `None` for any payload this cannot decide exactly.
fn assertion_passes(
    file: &Path,
    payload: &TypeScriptErrorPayload,
    thrown: &LiteralThrow,
    jest: bool,
) -> Option<bool> {
    use TypeScriptErrorPayloadKind as Kind;
    let expected = payload.expected.trim();
    let message = thrown.message_value.as_str();
    // `instanceof`: every built-in error is also an `Error`.
    let instance_of = |class: &str| {
        (class == "Error" || !thrown.own && BUILTIN_ERROR_CLASSES.contains(&class))
            .then(|| class == "Error" || class == thrown.class)
    };
    // `String(err)`, what `node:assert` tests a regex against.
    let string_form = || {
        if message.is_empty() {
            thrown.class.clone()
        } else {
            format!("{}: {message}", thrown.class)
        }
    };
    // `String(err)` starts with a name that an own class may set.
    if thrown.own
        && matches!(
            payload.kind,
            Kind::AssertThrowsRegex
                | Kind::AssertRejectsRegex
                | Kind::AssertThrowsContainsRegex
                | Kind::AssertRejectsContainsRegex
        )
    {
        return None;
    }
    match payload.kind {
        Kind::ThrowsLiteral | Kind::RejectsThrowLiteral | Kind::ChaiThrowLiteral => {
            Some(message.contains(&literal_string(file, expected)?))
        }
        Kind::ThrowsClass | Kind::RejectsThrowClass | Kind::ChaiThrowClass => instance_of(expected),
        Kind::ChaiThrowClassLiteral => {
            let (class, text) = expected.split_once(',')?;
            let class = instance_of(class.trim())?;
            Some(class && message.contains(&literal_string(file, text.trim())?))
        }
        // Jest and Vitest test the regex against `error.message`.
        Kind::ThrowsRegex | Kind::RejectsThrowRegex => {
            Some(message == plain_anchored_regex_text(expected)?)
        }
        Kind::AssertThrowsRegex | Kind::AssertRejectsRegex => {
            Some(string_form() == plain_anchored_regex_text(expected)?)
        }
        Kind::AssertThrowsContainsRegex | Kind::AssertRejectsContainsRegex => {
            Some(string_form().contains(&plain_unanchored_regex_text(expected)?))
        }
        // Jest compares a `toThrow` object by `message` alone. Under Vitest it
        // fails on both versions, so only a Jest test is read (#23033).
        Kind::ThrowsObject | Kind::RejectsThrowObject => {
            if !jest {
                return None;
            }
            let pinned = PinnedObject::read(file, expected)?;
            // An own class stays unread, as under Vitest (#23134).
            if thrown.own || pinned.name.is_some() || pinned.instance_of.is_some() {
                return None;
            }
            Some(message == pinned.message?)
        }
        Kind::RejectsMatchObject
        | Kind::AssertThrowsObject
        | Kind::AssertRejectsObject
        | Kind::AvaThrowsObject
        | Kind::AvaThrowsAsyncObject => {
            let pinned = PinnedObject::read(file, expected)?;
            if thrown.own && pinned.name.is_some() {
                return None;
            }
            let class = match &pinned.instance_of {
                Some(class) => instance_of(class)?,
                None => true,
            };
            Some(
                class
                    && pinned.name.is_none_or(|name| name == thrown.class)
                    && pinned.message.is_none_or(|text| text == message),
            )
        }
    }
}

fn literal_string(file: &Path, text: &str) -> Option<String> {
    let allocator = Allocator::default();
    match Parser::new(&allocator, text, source_type_for(file))
        .parse_expression()
        .ok()?
    {
        Expression::StringLiteral(literal) => Some(literal.value.to_string()),
        Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
            let [quasi] = template.quasis.as_slice() else {
                return None;
            };
            quasi.value.cooked.as_ref().map(ToString::to_string)
        }
        _ => None,
    }
}

/// An expected error: `{ name: "..", message: "..", instanceOf: X }` with no
/// other key, or a built-in `new X("..")`, which pins `name` and `message`.
#[derive(Default)]
struct PinnedObject {
    name: Option<String>,
    message: Option<String>,
    instance_of: Option<String>,
}

impl PinnedObject {
    fn read(file: &Path, text: &str) -> Option<Self> {
        if let Some(error) = literal_throw(file, &format!("throw {text};")) {
            return BUILTIN_ERROR_CLASSES
                .contains(&error.class.as_str())
                .then_some(Self {
                    name: Some(error.class),
                    message: Some(error.message_value),
                    instance_of: None,
                });
        }
        let allocator = Allocator::default();
        let Ok(Expression::ObjectExpression(object)) =
            Parser::new(&allocator, text, source_type_for(file)).parse_expression()
        else {
            return None;
        };
        let mut pinned = Self::default();
        for property in &object.properties {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return None;
            };
            if property.computed || property.method || property.shorthand {
                return None;
            }
            let key = match &property.key {
                PropertyKey::StaticIdentifier(key) => key.name.as_str(),
                PropertyKey::StringLiteral(key) => key.value.as_str(),
                _ => return None,
            };
            let (slot, value) = match (key, &property.value) {
                ("name", Expression::StringLiteral(value)) => {
                    (&mut pinned.name, value.value.as_str())
                }
                ("message", Expression::StringLiteral(value)) => {
                    (&mut pinned.message, value.value.as_str())
                }
                ("instanceOf", Expression::Identifier(value)) => {
                    (&mut pinned.instance_of, value.name.as_str())
                }
                _ => return None,
            };
            if slot.replace(value.to_string()).is_some() {
                return None;
            }
        }
        (pinned.name.is_some() || pinned.message.is_some() || pinned.instance_of.is_some())
            .then_some(pinned)
    }
}

/// Whether `file` declares, imports or assigns any of `names`, or reads any
/// of `refused`, at any depth. An unreadable or unparsed file may.
fn rebinds_any(
    root: &Path,
    file: &Path,
    names: &[String],
    refused: &'static [&'static str],
) -> bool {
    struct Rebinds<'n> {
        names: &'n [String],
        refused: &'n [&'n str],
        found: bool,
    }
    impl Rebinds<'_> {
        fn see(&mut self, name: &str) {
            self.found |= self.names.iter().any(|known| known == name);
        }
    }
    impl<'a> Visit<'a> for Rebinds<'_> {
        fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.see(&identifier.name);
        }

        fn visit_identifier_reference(
            &mut self,
            identifier: &oxc_ast::ast::IdentifierReference<'a>,
        ) {
            self.found |= self.refused.contains(&identifier.name.as_str());
        }

        fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
            match target {
                SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => self.see(&id.name),
                SimpleAssignmentTarget::StaticMemberExpression(member) => {
                    self.see(&member.property.name);
                }
                _ => {}
            }
            walk::walk_simple_assignment_target(self, target);
        }
    }
    let Some(source) = crate::analysis::committed_source::read_source_bytes(root, file)
        .ok()
        .flatten()
        .and_then(super::decode_source_bytes)
    else {
        return true;
    };
    let names = names.to_vec();
    parse_on_worker(file, &source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || parsed.panicked {
            return true;
        }
        let mut rebinds = Rebinds {
            names: &names,
            refused,
            found: false,
        };
        rebinds.visit_program(&parsed.program);
        rebinds.found
    })
    .unwrap_or(true)
}

/// The members of `expect` that only build a matcher argument.
const EXPECT_BUILDERS: [&str; 7] = [
    "any",
    "anything",
    "arrayContaining",
    "closeTo",
    "objectContaining",
    "stringContaining",
    "stringMatching",
];
const HOOKS: [&str; 6] = [
    "beforeEach",
    "beforeAll",
    "afterEach",
    "afterAll",
    "aroundEach",
    "aroundAll",
];

/// Calls of `expect` that leave the calling test running.
const RUNNING_MEMBERS: [&str; 4] = ["soft", "hasAssertions", "fail", "unreachable"];

/// Names whose call can end a test early, leave it out, or fail it whatever
/// the code does.
const STOPPING_CALLS: [&str; 9] = [
    "skip",
    "skipIf",
    "runIf",
    "todo",
    "fail",
    "unreachable",
    "pending",
    "plan",
    "exit",
];

/// The assertions of an AVA context: the only members of a context that an
/// earlier statement may use.
const AVA_ASSERTIONS: [&str; 18] = [
    "assert",
    "deepEqual",
    "false",
    "is",
    "like",
    "log",
    "not",
    "notDeepEqual",
    "notRegex",
    "notThrows",
    "notThrowsAsync",
    "pass",
    "regex",
    "snapshot",
    "throws",
    "throwsAsync",
    "true",
    "truthy",
];

/// Module replacements, on `vi`, `vitest` or `jest`.
const MODULE_REPLACEMENTS: [&str; 5] = [
    "mock",
    "doMock",
    "unstable_mockModule",
    "stubGlobal",
    "replaceProperty",
];

/// The root identifier of a callee such as `it.concurrent.each(rows)`, and
/// the member names on the way, innermost last.
fn callee_chain<'p, 'a>(callee: &'p Expression<'a>) -> (Option<&'p str>, Vec<&'p str>) {
    let mut members = Vec::new();
    let mut current = callee;
    loop {
        match current {
            Expression::Identifier(root) => return (Some(root.name.as_str()), members),
            Expression::StaticMemberExpression(member) => {
                members.push(member.property.name.as_str());
                current = &member.object;
            }
            Expression::CallExpression(inner) => current = &inner.callee,
            _ => return (None, members),
        }
    }
}

/// Whether `call` can end or leave out the test that reaches it.
fn stops_the_test(call: &CallExpression<'_>) -> bool {
    let (root, members) = callee_chain(&call.callee);
    root.into_iter()
        .chain(members)
        .any(|name| STOPPING_CALLS.contains(&name))
}

/// Whether anything in a test file can change what `expect` does, what a test
/// receives, or which module it imports: `expect` used other than as
/// `expect(..)`, a matcher builder or a call that leaves the test running
/// (`expect.extend`, an alias), `expect.assertions` outside a test, a module
/// or global replacement, an `eval`, an import that renames `expect` or a
/// hook, or a hook that takes a parameter or skips (#23033).
#[derive(Default)]
struct Tampers {
    found: bool,
    /// How many test callbacks enclose the node.
    tests: usize,
    /// How many hook callbacks enclose the node.
    hooks: usize,
}

impl<'a> Visit<'a> for Tampers {
    fn visit_identifier_reference(&mut self, identifier: &oxc_ast::ast::IdentifierReference<'a>) {
        self.found |= matches!(identifier.name.as_str(), "expect" | "eval");
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let (root, members) = callee_chain(&call.callee);
        let hook = match &call.callee {
            Expression::Identifier(callee) => HOOKS.contains(&callee.name.as_str()),
            Expression::StaticMemberExpression(member) => {
                HOOKS.contains(&member.property.name.as_str())
            }
            _ => false,
        };
        if hook {
            self.found |= call
                .arguments
                .first()
                .and_then(|argument| argument.as_expression())
                .and_then(callback)
                .is_none_or(|(params, _)| {
                    params.items.len() + usize::from(params.rest.is_some()) > 0
                });
        }
        self.found |= self.hooks > 0 && stops_the_test(call);
        self.found |= matches!(root, Some("vi" | "vitest" | "jest"))
            && members
                .iter()
                .any(|member| MODULE_REPLACEMENTS.contains(member));
        let test = matches!(root, Some("test" | "it" | "specify"))
            && call.arguments.iter().any(|argument| {
                argument
                    .as_expression()
                    .is_some_and(|argument| callback(argument).is_some())
            });
        self.tests += usize::from(test);
        self.hooks += usize::from(hook);
        let is_expect = |object: &Expression<'_>| matches!(object, Expression::Identifier(id) if id.name == "expect");
        // The object still to walk, when the callee is a call that leaves
        // `expect` as it is.
        let kept = match &call.callee {
            Expression::StaticMemberExpression(member) => {
                let name = member.property.name.as_str();
                let negated = matches!(&member.object, Expression::StaticMemberExpression(not)
                    if not.property.name == "not" && is_expect(&not.object));
                let own = is_expect(&member.object)
                    && (RUNNING_MEMBERS.contains(&name) || name == "assertions" && self.tests > 0);
                if negated || own {
                    Some(None)
                } else {
                    // `request(app).get("/").expect(200)`
                    (name == "expect").then_some(Some(&member.object))
                }
            }
            _ => None,
        };
        if let Some(Some(object)) = kept {
            self.visit_expression(object);
        }
        if kept.is_some() || is_expect(&call.callee) {
            for argument in &call.arguments {
                self.visit_argument(argument);
            }
        } else {
            walk::walk_call_expression(self, call);
        }
        self.tests -= usize::from(test);
        self.hooks -= usize::from(hook);
    }

    fn visit_static_member_expression(&mut self, member: &StaticMemberExpression<'a>) {
        self.found |= member.property.name == "expect"
            || member.property.name == "extend"
                && matches!(&member.object, Expression::Identifier(object) if object.name == "expect");
        let builder = matches!(&member.object, Expression::Identifier(object) if object.name == "expect")
            && EXPECT_BUILDERS.contains(&member.property.name.as_str());
        if !builder {
            walk::walk_static_member_expression(self, member);
        }
    }

    fn visit_import_specifier(&mut self, specifier: &ImportSpecifier<'a>) {
        let imported = specifier.imported.name();
        self.found |= (imported == "expect" || HOOKS.contains(&imported.as_str()))
            && specifier.local.name != imported.as_str();
    }
}

fn callback<'p, 'a>(
    expression: &'p Expression<'a>,
) -> Option<(&'p FormalParameters<'a>, &'p FunctionBody<'a>)> {
    match expression {
        Expression::ArrowFunctionExpression(arrow) => Some((&*arrow.params, &*arrow.body)),
        Expression::FunctionExpression(function) if !function.generator => {
            Some((&*function.params, &**function.body.as_ref()?))
        }
        _ => None,
    }
}

/// Where a `test(..)` / `it(..)` starts, with its callback.
type Registered<'p, 'a> = (u32, &'p FormalParameters<'a>, &'p FunctionBody<'a>);

/// Whether an options object leaves its test or suite running: literal keys
/// and values, and none of `skip`, `todo` or `fails`. Which tests `only`
/// leaves out is read when tests are indexed (#17986).
fn options_keep_running(options: &Expression<'_>) -> bool {
    let Expression::ObjectExpression(options) = options else {
        return false;
    };
    options.properties.iter().all(|property| {
        matches!(property, ObjectPropertyKind::ObjectProperty(property)
            if !property.computed
                && !property.method
                && !property.shorthand
                && property.key.static_name().is_some_and(|key| {
                    !matches!(
                        key.as_ref(),
                        "skip" | "skipIf" | "runIf" | "todo" | "fails" | "expectFailure"
                    )
                })
                && is_inert(&property.value, Inert::Literal))
    })
}

/// The callback of a registration's arguments: `(title, fn)`, with a time
/// limit or an options object as a third argument, or options as the second.
fn registered_body<'p, 'a>(
    arguments: &'p [oxc_ast::ast::Argument<'a>],
) -> Option<(&'p FormalParameters<'a>, &'p FunctionBody<'a>)> {
    let arguments: Vec<_> = arguments
        .iter()
        .map(|argument| argument.as_expression())
        .collect::<Option<_>>()?;
    // A title is anything that cannot itself be the callback or the options.
    let title = arguments.first()?;
    if callback(title).is_some() || matches!(title, Expression::ObjectExpression(_)) {
        return None;
    }
    match arguments.as_slice() {
        [_, body] => callback(body),
        [_, body, Expression::NumericLiteral(_)] => callback(body),
        [_, body, options] if options_keep_running(options) => callback(body),
        [_, options, body] if options_keep_running(options) => callback(body),
        _ => None,
    }
}

/// Every `test` / `it` callback registered at the top level or in a
/// `describe` with no parameters, in source order. Only `.only`,
/// `.concurrent` and `.sequential` may stand on the registration.
fn registered_callbacks<'p, 'a>(
    statements: &'p [Statement<'a>],
    found: &mut Vec<Registered<'p, 'a>>,
) {
    for statement in statements {
        let Statement::ExpressionStatement(statement) = statement else {
            // Nothing is registered after a `return` or a `throw`.
            if matches!(
                statement,
                Statement::ReturnStatement(_) | Statement::ThrowStatement(_)
            ) {
                break;
            }
            continue;
        };
        let Expression::CallExpression(call) = &statement.expression else {
            continue;
        };
        let mut callee = &call.callee;
        while let Expression::StaticMemberExpression(member) = callee {
            if !matches!(
                member.property.name.as_str(),
                "only" | "concurrent" | "sequential"
            ) {
                break;
            }
            callee = &member.object;
        }
        let Expression::Identifier(callee) = callee else {
            continue;
        };
        let Some((params, body)) = registered_body(&call.arguments) else {
            continue;
        };
        match callee.name.as_str() {
            "test" | "it" => found.push((call.span.start, params, body)),
            "describe" | "suite" if params.items.is_empty() && params.rest.is_none() => {
                registered_callbacks(&body.statements, found);
            }
            _ => {}
        }
    }
}

/// The call an assertion statement makes: `expect(..).toThrow(..)`,
/// `await assert.rejects(..)`, `return assert.rejects(..)`.
fn statement_call<'p, 'a>(statement: &'p Statement<'a>) -> Option<&'p CallExpression<'a>> {
    let expression = match statement {
        Statement::ExpressionStatement(statement) => &statement.expression,
        Statement::ReturnStatement(statement) => statement.argument.as_ref()?,
        _ => return None,
    };
    match expression {
        Expression::CallExpression(call) => Some(call),
        Expression::AwaitExpression(awaited) => match &awaited.argument {
            Expression::CallExpression(call) => Some(call),
            _ => None,
        },
        _ => None,
    }
}

/// The `expect(x)` at the root of a matcher chain such as
/// `expect(x).rejects.toThrow(y)`.
fn expect_root<'p, 'a>(call: &'p CallExpression<'a>) -> Option<&'p CallExpression<'a>> {
    if matches!(&call.callee, Expression::Identifier(callee) if callee.name == "expect") {
        return Some(call);
    }
    let Expression::StaticMemberExpression(matcher) = &call.callee else {
        return None;
    };
    let mut object = &matcher.object;
    loop {
        match object {
            Expression::StaticMemberExpression(member) => object = &member.object,
            Expression::CallExpression(inner) => return expect_root(inner),
            _ => return None,
        }
    }
}

/// A literal written in place, as its kind and value.
fn primitive(expression: &Expression<'_>) -> Option<(u8, String)> {
    match expression {
        Expression::BooleanLiteral(value) => Some((0, value.value.to_string())),
        Expression::NumericLiteral(value) => Some((1, value.value.to_string())),
        Expression::StringLiteral(value) => Some((2, value.value.to_string())),
        Expression::NullLiteral(_) => Some((3, "null".to_string())),
        Expression::Identifier(id) if id.name == "undefined" => Some((4, String::new())),
        _ => None,
    }
}

fn is_truthy(value: &(u8, String)) -> bool {
    !matches!(
        (value.0, value.1.as_str()),
        (0, "false") | (1, "0") | (2, "") | (3 | 4, _)
    )
}

/// Whether an assertion of literals alone fails as written
/// (`expect(1).toBe(2)`, `assert(false)`), so nothing after it runs.
fn fails_as_written(call: &CallExpression<'_>) -> bool {
    let argument = |call: &CallExpression<'_>, at: usize| {
        call.arguments
            .get(at)
            .and_then(|argument| argument.as_expression())
            .and_then(primitive)
    };
    match &call.callee {
        Expression::Identifier(callee) if callee.name == "assert" => {
            argument(call, 0).is_some_and(|value| !is_truthy(&value))
        }
        Expression::StaticMemberExpression(member) => {
            let name = member.property.name.as_str();
            if matches!(&member.object, Expression::Identifier(object) if object.name == "assert") {
                return match (argument(call, 0), argument(call, 1)) {
                    (Some(value), _) if name == "ok" => !is_truthy(&value),
                    (Some(left), Some(right)) => {
                        matches!(
                            name,
                            "equal" | "strictEqual" | "deepEqual" | "deepStrictEqual"
                        ) && left.0 == right.0
                            && left.1 != right.1
                    }
                    _ => false,
                };
            }
            let (object, negated) = match &member.object {
                Expression::StaticMemberExpression(not) if not.property.name == "not" => {
                    (&not.object, true)
                }
                object => (object, false),
            };
            let Expression::CallExpression(expected) = object else {
                return false;
            };
            if !matches!(&expected.callee, Expression::Identifier(id) if id.name == "expect") {
                return false;
            }
            let Some(actual) = argument(expected, 0) else {
                return false;
            };
            let holds = match name {
                "toBe" | "toEqual" | "toStrictEqual" => match argument(call, 0) {
                    Some(value) => actual == value,
                    None => return false,
                },
                "toBeTruthy" => is_truthy(&actual),
                "toBeFalsy" => !is_truthy(&actual),
                "toBeNull" => actual.0 == 3,
                "toBeUndefined" => actual.0 == 4,
                "toBeDefined" => actual.0 != 4,
                _ => return false,
            };
            holds == negated
        }
        _ => false,
    }
}

/// What one statement before an assertion does to the run of its test.
struct Passes<'n> {
    /// The callback's parameter.
    context: Option<&'n str>,
    /// Whether the test may not get past the statement.
    stops: bool,
    /// How many functions enclose the node.
    functions: usize,
    /// The names the statement declares or assigns.
    rebound: Vec<String>,
}

impl Passes<'_> {
    /// Whether `argument` of an `await` is an assertion: any other promise may
    /// never settle.
    fn awaits_assertion(&self, argument: &Expression<'_>) -> bool {
        let Expression::CallExpression(call) = argument else {
            return false;
        };
        if expect_root(call).is_some() {
            return true;
        }
        match &call.callee {
            Expression::Identifier(callee) => {
                matches!(callee.name.as_str(), "rejects" | "doesNotReject")
            }
            Expression::StaticMemberExpression(member) => {
                let name = member.property.name.as_str();
                matches!(&member.object, Expression::Identifier(object)
                    if object.name == "assert" && matches!(name, "rejects" | "doesNotReject")
                        || self.context == Some(object.name.as_str())
                            && matches!(name, "throwsAsync" | "notThrowsAsync"))
            }
            _ => false,
        }
    }
}

impl<'a> Visit<'a> for Passes<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        self.stops |= stops_the_test(call) || fails_as_written(call);
        match &call.callee {
            Expression::ComputedMemberExpression(_) => self.stops = true,
            Expression::StaticMemberExpression(member) => {
                // A spy can replace the owner itself.
                self.stops |= member.property.name == "spyOn"
                    && !matches!(
                        call.arguments.first().and_then(|argument| argument.as_expression()),
                        Some(Expression::Identifier(object))
                            if matches!(object.name.as_str(), "console" | "process" | "Math" | "Date")
                    );
                if matches!(&member.object, Expression::Identifier(object)
                    if self.context == Some(object.name.as_str()))
                    && AVA_ASSERTIONS.contains(&member.property.name.as_str())
                {
                    for argument in &call.arguments {
                        self.visit_argument(argument);
                    }
                    return;
                }
            }
            _ => {}
        }
        walk::walk_call_expression(self, call);
    }

    fn visit_await_expression(&mut self, awaited: &oxc_ast::ast::AwaitExpression<'a>) {
        self.stops |= self.functions == 0 && !self.awaits_assertion(&awaited.argument);
        walk::walk_await_expression(self, awaited);
    }

    fn visit_arrow_function_expression(
        &mut self,
        arrow: &oxc_ast::ast::ArrowFunctionExpression<'a>,
    ) {
        self.functions += 1;
        walk::walk_arrow_function_expression(self, arrow);
        self.functions -= 1;
    }

    fn visit_function(
        &mut self,
        function: &oxc_ast::ast::Function<'a>,
        flags: oxc_syntax::scope::ScopeFlags,
    ) {
        self.functions += 1;
        walk::walk_function(self, function, flags);
        self.functions -= 1;
    }

    fn visit_this_expression(&mut self, _: &oxc_ast::ast::ThisExpression) {
        self.stops = true;
    }

    fn visit_identifier_reference(&mut self, identifier: &oxc_ast::ast::IdentifierReference<'a>) {
        self.stops |= self.context == Some(identifier.name.as_str());
    }

    fn visit_binding_identifier(&mut self, identifier: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.rebound.push(identifier.name.to_string());
    }

    fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
        match target {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(id) => {
                self.rebound.push(id.name.to_string());
            }
            SimpleAssignmentTarget::StaticMemberExpression(member) => {
                self.rebound.push(member.property.name.to_string());
            }
            SimpleAssignmentTarget::ComputedMemberExpression(_) => self.stops = true,
            _ => {}
        }
        walk::walk_simple_assignment_target(self, target);
    }
}

/// Whether each `expect.assertions(n)` of a callback names the number of
/// `expect(..)` calls written in it. Another number fails the test on both
/// versions.
fn assertion_count_holds(body: &FunctionBody<'_>) -> bool {
    #[derive(Default)]
    struct Count {
        calls: usize,
        declared: Vec<Option<String>>,
    }
    impl<'a> Visit<'a> for Count {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let (root, members) = callee_chain(&call.callee);
            if root == Some("expect") {
                match &call.callee {
                    Expression::Identifier(_) => self.calls += 1,
                    _ if members == ["soft"] => self.calls += 1,
                    _ if members == ["assertions"] => {
                        self.declared.push(match call.arguments.as_slice() {
                            [oxc_ast::ast::Argument::NumericLiteral(count)] => {
                                Some(count.value.to_string())
                            }
                            _ => None,
                        });
                    }
                    _ => {}
                }
            }
            walk::walk_call_expression(self, call);
        }
    }
    let mut count = Count::default();
    count.visit_function_body(body);
    count
        .declared
        .iter()
        .all(|declared| declared.as_deref() == Some(count.calls.to_string().as_str()))
}

/// What one test callback shows about the assertions in it.
struct TestRun {
    /// Whether the callback takes a context parameter, read for AVA only.
    context: bool,
    /// The names declared or assigned by the statements read so far.
    rebound: Vec<String>,
    /// By the byte where an actual argument starts: how much of `rebound`
    /// stands before that assertion, and whether it is the runner's own.
    witnesses: HashMap<u32, (usize, bool)>,
}

/// The test callbacks of a test file nothing tampers with ([`Tampers`]), by
/// the line each starts on.
struct FileRuns {
    tests: HashMap<usize, TestRun>,
}

impl FileRuns {
    /// `None` for a file that cannot be read or is tampered with.
    fn read(root: &Path, file: &Path) -> Option<Self> {
        let source = crate::analysis::committed_source::read_source_bytes(root, file)
            .ok()
            .flatten()
            .and_then(super::decode_source_bytes)?;
        parse_on_worker(file, &source, |file, source, allocator| {
            let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
            if !parsed.errors.is_empty() || parsed.panicked {
                return None;
            }
            let mut tampers = Tampers::default();
            tampers.visit_program(&parsed.program);
            if tampers.found {
                return None;
            }
            let line_starts: Vec<u32> = source
                .match_indices('\n')
                .filter_map(|(at, _)| u32::try_from(at).ok())
                .collect();
            let line_of = |offset: u32| line_starts.partition_point(|at| *at < offset) + 1;
            let mut registered = Vec::new();
            registered_callbacks(&parsed.program.body, &mut registered);
            let mut tests = HashMap::new();
            let mut seen = BTreeSet::new();
            for (at, params, body) in registered {
                // The first test on a line is the one that line names.
                let line = line_of(at);
                if !seen.insert(line) {
                    continue;
                }
                if let Some(run) = test_run(params, body) {
                    tests.insert(line, run);
                }
            }
            Some(Self { tests })
        })
        .ok()
        .flatten()
    }

    /// Whether the assertion whose actual argument starts at byte `start`, in
    /// the test on `line`, is one the runner reaches and reads with its own
    /// matcher, returning the names rebound before it. It is a direct
    /// statement of a test callback, and the statements before it are
    /// expression statements and `const` / `let` declarations the test gets
    /// past ([`Passes`]). A statement that may fail is not one of the
    /// refusals: a test red on both versions reads as it does elsewhere. The
    /// callback takes no parameter, except the context of an AVA assertion
    /// (`t.throws`). `None` for every other shape (#23033).
    fn assertion_runs(
        &self,
        line: usize,
        start: u32,
        kind: TypeScriptErrorPayloadKind,
    ) -> Option<&[String]> {
        let test = self.tests.get(&line)?;
        let ava = matches!(
            kind,
            TypeScriptErrorPayloadKind::AvaThrowsObject
                | TypeScriptErrorPayloadKind::AvaThrowsAsyncObject
        );
        if test.context && !ava {
            return None;
        }
        let (before, own) = *test.witnesses.get(&start)?;
        own.then(|| &test.rebound[..before])
    }
}

/// Read one test callback's statements.
fn test_run(params: &FormalParameters<'_>, body: &FunctionBody<'_>) -> Option<TestRun> {
    let context = match params.items.as_slice() {
        [] => None,
        [item] => match &item.pattern {
            BindingPattern::BindingIdentifier(id) => Some(id.name.as_str()),
            _ => return None,
        },
        _ => return None,
    };
    if params.rest.is_some() || !assertion_count_holds(body) {
        return None;
    }
    let mut run = TestRun {
        context: context.is_some(),
        rebound: Vec::new(),
        witnesses: HashMap::new(),
    };
    let mut passes = Passes {
        context,
        stops: false,
        functions: 0,
        rebound: Vec::new(),
    };
    for statement in &body.statements {
        if let Some(call) = statement_call(statement) {
            let expected = expect_root(call);
            let asserting = expected.unwrap_or(call);
            if let Some(start) = asserting
                .arguments
                .first()
                .map(|argument| argument.span().start)
            {
                let own = expected.is_some()
                    || match &call.callee {
                        Expression::Identifier(callee) => {
                            matches!(callee.name.as_str(), "throws" | "rejects")
                        }
                        Expression::StaticMemberExpression(member) => matches!(
                            &member.object,
                            Expression::Identifier(object)
                                if object.name == "assert"
                                    || context == Some(object.name.as_str())
                        ),
                        _ => false,
                    };
                run.witnesses
                    .entry(start)
                    .or_insert((run.rebound.len(), own));
            }
        }
        match statement {
            Statement::EmptyStatement(_) => {}
            Statement::ExpressionStatement(_) => passes.visit_statement(statement),
            Statement::VariableDeclaration(declaration)
                if matches!(
                    declaration.kind,
                    VariableDeclarationKind::Const | VariableDeclarationKind::Let
                ) =>
            {
                passes.visit_statement(statement);
            }
            _ => break,
        }
        // A local `expect` or `assert` is not the runner's.
        if passes.stops
            || passes
                .rebound
                .iter()
                .any(|name| matches!(name.as_str(), "expect" | "assert") || context == Some(name))
        {
            break;
        }
        run.rebound.append(&mut passes.rebound);
    }
    Some(run)
}

/// `throw [new] X(<one string literal>)`, the only throw whose whole
/// observable change a message or class pin can be checked against.
struct LiteralThrow {
    class: String,
    message_value: String,
    /// The class is the project's own, and its reader gave the message.
    own: bool,
}

/// The errors both versions of the changed `throw` construct: a built-in
/// class with one string literal, or the project's own class when it can be
/// followed to its message (#23134).
fn witnessed_throws(
    root: &Path,
    file: &Path,
    view: &BracedGuardThrow,
) -> Option<(LiteralThrow, LiteralThrow)> {
    if let Some((old, new)) = super::error_payload_guard::own_error_messages(
        root,
        file,
        &view.old_statement,
        &view.statement,
    ) {
        let own = |message_value| LiteralThrow {
            class: String::new(),
            message_value,
            own: true,
        };
        return Some((own(old), own(new)));
    }
    Some((
        literal_throw(file, &view.old_statement)?,
        literal_throw(file, &view.statement)?,
    ))
}

fn literal_throw(file: &Path, statement: &str) -> Option<LiteralThrow> {
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, statement, source_type_for(file)).parse();
    if !parsed.errors.is_empty() || parsed.panicked {
        return None;
    }
    let [Statement::ThrowStatement(throw)] = parsed.program.body.as_slice() else {
        return None;
    };
    let (callee, arguments) = match &throw.argument {
        Expression::NewExpression(new) if new.type_arguments.is_none() => {
            (&new.callee, &new.arguments)
        }
        Expression::CallExpression(call) if call.type_arguments.is_none() && !call.optional => {
            (&call.callee, &call.arguments)
        }
        _ => return None,
    };
    let Expression::Identifier(class) = callee else {
        return None;
    };
    let [argument] = arguments.as_slice() else {
        return None;
    };
    let Some(Expression::StringLiteral(message)) = argument.as_expression() else {
        return None;
    };
    Some(LiteralThrow {
        class: class.name.to_string(),
        message_value: message.value.to_string(),
        own: false,
    })
}

/// What an expression may read without running any code.
#[derive(Clone, Copy)]
enum Inert<'n> {
    /// Literals only: a test's argument.
    Literal,
    /// Literals and plain reads of these bindings: a `const` / `let`
    /// initializer.
    Reads(&'n [String]),
}

/// Whether evaluating `expression` can neither run code nor throw. A
/// whitelist: any other expression is not inert.
fn is_inert(expression: &Expression<'_>, scope: Inert<'_>) -> bool {
    let inner = |expression: &Expression<'_>| is_inert(expression, scope);
    match expression {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_) => true,
        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
        Expression::Identifier(identifier) => {
            let name = identifier.name.as_str();
            matches!(name, "undefined" | "NaN" | "Infinity")
                || match scope {
                    Inert::Literal => false,
                    Inert::Reads(names) => names.iter().any(|known| known == name),
                }
        }
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .all(|element| element.as_expression().is_some_and(inner)),
        Expression::ObjectExpression(object) => object.properties.iter().all(|property| {
            matches!(
                property,
                ObjectPropertyKind::ObjectProperty(property)
                    if property.kind == PropertyKind::Init
                        && !property.computed
                        && !property.method
                        && !property.shorthand
                        && inner(&property.value)
            )
        }),
        Expression::UnaryExpression(unary) => {
            unary.operator == UnaryOperator::UnaryNegation
                && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        Expression::ParenthesizedExpression(parens) => inner(&parens.expression),
        _ => false,
    }
}

fn is_literal_argument(file: &Path, argument: &str) -> bool {
    let allocator = Allocator::default();
    Parser::new(&allocator, argument, source_type_for(file))
        .parse_expression()
        .is_ok_and(|expression| is_inert(&expression, Inert::Literal))
}

/// What the call's argument at one position must be for a condition to be
/// sure not to throw.
#[derive(Clone, Copy)]
enum ArgumentNeed {
    /// A number literal: it is compared with a number.
    Number(usize),
    /// A string or array literal: its `.length` is read.
    Sized(usize),
}

impl ArgumentNeed {
    fn holds(self, file: &Path, arguments: &[String]) -> bool {
        let (Self::Number(index) | Self::Sized(index)) = self;
        let Some(argument) = arguments.get(index) else {
            return false;
        };
        let allocator = Allocator::default();
        Parser::new(&allocator, argument, source_type_for(file))
            .parse_expression()
            .is_ok_and(|expression| match self {
                Self::Number(_) => is_number_literal(&expression),
                Self::Sized(_) => match &expression {
                    Expression::StringLiteral(_) | Expression::ArrayExpression(_) => true,
                    Expression::TemplateLiteral(template) => template.expressions.is_empty(),
                    _ => false,
                },
            })
    }
}

fn is_number_literal(expression: &Expression<'_>) -> bool {
    match expression {
        Expression::NumericLiteral(_) => true,
        Expression::UnaryExpression(unary) => {
            unary.operator == UnaryOperator::UnaryNegation
                && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        Expression::ParenthesizedExpression(parens) => is_number_literal(&parens.expression),
        _ => false,
    }
}

/// The position of the parameter `expression` reads, when it is a plain read.
fn parameter(expression: &Expression<'_>, params: &[String]) -> Option<usize> {
    match expression {
        Expression::Identifier(identifier) => params
            .iter()
            .position(|name| name == identifier.name.as_str()),
        Expression::ParenthesizedExpression(parens) => parameter(&parens.expression, params),
        _ => None,
    }
}

/// Whether evaluating a guard condition cannot throw, adding what the call's
/// arguments must be for that. A whitelist: parameters, string, number,
/// boolean and `null` literals, `===`, `!==`, `!`, `&&`, `||`, parentheses,
/// `typeof <parameter>`, `<parameter>.length`, and `<` `<=` `>` `>=` of a
/// parameter or its `.length` with a number literal.
fn total_condition(
    expression: &Expression<'_>,
    params: &[String],
    needs: &mut Vec<ArgumentNeed>,
) -> bool {
    match expression {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::Identifier(_) => parameter(expression, params).is_some(),
        Expression::ParenthesizedExpression(parens) => {
            total_condition(&parens.expression, params, needs)
        }
        Expression::UnaryExpression(unary) => match unary.operator {
            UnaryOperator::LogicalNot => total_condition(&unary.argument, params, needs),
            UnaryOperator::Typeof => parameter(&unary.argument, params).is_some(),
            UnaryOperator::UnaryNegation => is_number_literal(expression),
            _ => false,
        },
        Expression::LogicalExpression(logical) => {
            logical.operator != LogicalOperator::Coalesce
                && total_condition(&logical.left, params, needs)
                && total_condition(&logical.right, params, needs)
        }
        Expression::BinaryExpression(binary) => match binary.operator {
            BinaryOperator::StrictEquality | BinaryOperator::StrictInequality => {
                total_condition(&binary.left, params, needs)
                    && total_condition(&binary.right, params, needs)
            }
            BinaryOperator::LessThan
            | BinaryOperator::LessEqualThan
            | BinaryOperator::GreaterThan
            | BinaryOperator::GreaterEqualThan => {
                let (value, bound) = if is_number_literal(&binary.right) {
                    (&binary.left, &binary.right)
                } else {
                    (&binary.right, &binary.left)
                };
                if !is_number_literal(bound) {
                    false
                } else if let Some(index) = parameter(value, params) {
                    needs.push(ArgumentNeed::Number(index));
                    true
                } else {
                    matches!(value, Expression::StaticMemberExpression(_))
                        && total_condition(value, params, needs)
                }
            }
            _ => false,
        },
        Expression::StaticMemberExpression(member) => {
            let Some(index) = parameter(&member.object, params) else {
                return false;
            };
            needs.push(ArgumentNeed::Sized(index));
            !member.optional && member.property.name == "length"
        }
        _ => false,
    }
}

/// How the error of the owner reaches the test.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ErrorPath {
    /// The call throws.
    Throws,
    /// The owner is `async`: the call gives a promise that rejects.
    Rejects,
}

/// Whether the `if` on line `offset` of the owner is a direct statement of its
/// body that nothing runs before except inert declarations and `if` exits
/// whose conditions cannot throw, returning whether the owner is `async` and
/// what the call's arguments must be for that. The owner must be a plain
/// function, a `const` bound to one, or a method or constructor of a class,
/// not a generator, with plain identifier parameters: a helper that throws
/// first, a `try` around the guard, a member read of `null` or a
/// generator that never starts would each let a pinned error pass or fail on
/// both versions.
fn guard_runs_first(
    file: &Path,
    source: &str,
    offset: usize,
) -> Option<(ErrorPath, Vec<ArgumentNeed>)> {
    // A method parses only inside a class; the lines keep their numbers.
    let in_class = format!("class __ripr {{ {source}\n}}");
    [source, in_class.as_str()]
        .into_iter()
        .find_map(|source| function_guard_runs_first(file, source, offset))
}

fn function_guard_runs_first(
    file: &Path,
    source: &str,
    offset: usize,
) -> Option<(ErrorPath, Vec<ArgumentNeed>)> {
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if !parsed.errors.is_empty() || parsed.panicked {
            return None;
        }
        let (kind, params, body) = parsed.program.body.first().and_then(plain_function)?;
        let params = plain_parameters(params)?;
        // A hoisted `function id() {}` replaces the argument `id`.
        let replaced = body.statements.iter().any(|statement| {
            matches!(statement, Statement::FunctionDeclaration(function)
            if function.id.as_ref().is_some_and(|id| {
                params.iter().any(|param| param == id.name.as_str())
            }))
        });
        if replaced {
            return None;
        }
        let mut names = params.clone();
        let mut needs = Vec::new();
        for statement in &body.statements {
            let start = statement.span().start as usize;
            let line = source
                .get(..start)
                .map(|before| before.matches('\n').count());
            match statement {
                Statement::IfStatement(branch) => {
                    if branch.alternate.is_some()
                        || !total_condition(&branch.test, &params, &mut needs)
                    {
                        return None;
                    }
                    if line == Some(offset) {
                        return Some((kind, needs));
                    }
                    if !exits_at_once(&branch.consequent) {
                        return None;
                    }
                }
                Statement::EmptyStatement(_) => {}
                Statement::VariableDeclaration(declaration) => {
                    if !inert_declaration(declaration, &mut names) {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        None
    })
    .ok()
    .flatten()
}

/// The parameters and body of the owner's one plain function.
fn plain_function<'p, 'a>(
    statement: &'p Statement<'a>,
) -> Option<(ErrorPath, &'p FormalParameters<'a>, &'p FunctionBody<'a>)> {
    let kind = |is_async| {
        if is_async {
            ErrorPath::Rejects
        } else {
            ErrorPath::Throws
        }
    };
    let function = |function: &'p oxc_ast::ast::Function<'a>| {
        (!function.generator && function.this_param.is_none())
            .then(|| {
                Some((
                    kind(function.r#async),
                    &*function.params,
                    &**function.body.as_ref()?,
                ))
            })
            .flatten()
    };
    // The owner source of a `const` arrow is the arrow expression alone; a
    // declared function's is the declaration without its `export`.
    match statement {
        Statement::FunctionDeclaration(declared) => function(declared),
        Statement::ClassDeclaration(class) => match class.body.body.as_slice() {
            [ClassElement::MethodDefinition(method)]
                if method.decorators.is_empty()
                    && matches!(
                        method.kind,
                        MethodDefinitionKind::Method | MethodDefinitionKind::Constructor
                    ) =>
            {
                function(&method.value)
            }
            _ => None,
        },
        Statement::ExpressionStatement(expression) => match &expression.expression {
            Expression::ArrowFunctionExpression(arrow) => {
                (!arrow.expression).then_some((kind(arrow.r#async), &*arrow.params, &*arrow.body))
            }
            _ => None,
        },
        _ => None,
    }
}

/// The parameter names, when every parameter is a plain identifier: binding a
/// destructured one can throw, and a default or a rest changes what the body
/// sees.
fn plain_parameters(params: &FormalParameters<'_>) -> Option<Vec<String>> {
    if params.rest.is_some() {
        return None;
    }
    params
        .items
        .iter()
        .map(|item| match &item.pattern {
            BindingPattern::BindingIdentifier(id) if item.initializer.is_none() => {
                Some(id.name.to_string())
            }
            _ => None,
        })
        .collect()
}

fn inert_declaration(declaration: &VariableDeclaration<'_>, names: &mut Vec<String>) -> bool {
    if !matches!(
        declaration.kind,
        VariableDeclarationKind::Const | VariableDeclarationKind::Let
    ) {
        return false;
    }
    declaration.declarations.iter().all(|declarator| {
        let BindingPattern::BindingIdentifier(id) = &declarator.id else {
            return false;
        };
        let inert = declarator
            .init
            .as_ref()
            .is_none_or(|init| is_inert(init, Inert::Reads(names)));
        names.push(id.name.to_string());
        inert
    })
}

/// Whether an arm is one `return` or `throw`, bare or in a block.
fn exits_at_once(arm: &Statement<'_>) -> bool {
    match arm {
        Statement::ReturnStatement(_) | Statement::ThrowStatement(_) => true,
        Statement::BlockStatement(block) => matches!(
            block.body.as_slice(),
            [Statement::ReturnStatement(_) | Statement::ThrowStatement(_)]
        ),
        _ => false,
    }
}

/// Whether the checked value is the promise of the call itself:
/// `load(-1)` or `() => load(-1)`. A block body can drop it, and an awaited
/// one throws before the check.
fn hands_promise_on(observed: &str) -> bool {
    !observed.starts_with("await")
        && observed
            .split_once("=>")
            .is_none_or(|(_, body)| !body.trim_start().starts_with('{'))
}

/// The arguments of `observed` when it is nothing but one call of the owner,
/// bare or as the body of a parameterless arrow (`() => price(1)`).
fn sole_owner_call(observed: &str, name: &str, receivers: &[String]) -> Option<Vec<String>> {
    let mut call = observed.trim();
    call = call.strip_prefix("async ").unwrap_or(call).trim_start();
    if let Some(body) = call.strip_prefix("()") {
        call = body.trim_start().strip_prefix("=>")?.trim();
        if let Some(block) = call.strip_prefix('{') {
            call = block
                .strip_suffix('}')?
                .trim()
                .trim_end_matches(';')
                .trim_end();
        }
    }
    call = call.strip_prefix("await ").unwrap_or(call).trim_start();
    let starts_with_owner = std::iter::once(String::new())
        .chain(receivers.iter().map(|receiver| format!("{receiver}.")))
        .any(|head| {
            call.strip_prefix(head.as_str())
                .and_then(|rest| rest.strip_prefix(name))
                .is_some_and(|rest| rest.trim_start().starts_with('('))
        });
    if !starts_with_owner || !call.ends_with(')') || call.contains(';') {
        return None;
    }
    // A second call of the owner, in an argument or chained on, is refused.
    let mut calls = owner_call_arguments(call, name, receivers);
    (calls.len() == 1).then(|| calls.remove(0))
}

fn guard_throw<'a>(file: &Path, line: &'a str) -> Option<GuardThrow<'a>> {
    if !line.starts_with("if") || !line.contains("throw") {
        return None;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, line, source_type_for(file)).parse();
    if !parsed.errors.is_empty() || parsed.panicked {
        return None;
    }
    let [Statement::IfStatement(branch)] = parsed.program.body.as_slice() else {
        return None;
    };
    let throw = guarded_throw(branch)?;
    let start = throw.start as usize;
    let end = throw.end as usize;
    let comment = line.get(branch.span.end as usize..)?.trim_start();
    if branch.span.start != 0 || !(comment.is_empty() || comment.starts_with("//")) {
        return None;
    }
    Some(GuardThrow {
        guard: line.get(..start)?,
        statement: line.get(start..end)?,
        comment: line.get(end..)?,
    })
}

/// The `throw` an `else`-less `if` runs, bare or alone in its block.
fn guarded_throw(branch: &IfStatement<'_>) -> Option<oxc_span::Span> {
    if branch.alternate.is_some() {
        return None;
    }
    match &branch.consequent {
        Statement::ThrowStatement(throw) => Some(throw.span),
        Statement::BlockStatement(block) => match block.body.as_slice() {
            [Statement::ThrowStatement(throw)] => Some(throw.span),
            _ => None,
        },
        _ => None,
    }
}

struct Insertion {
    /// Byte offset in the owner source after the previous statement, or after
    /// the enclosing block's `{`.
    at: usize,
    needs_semicolon: bool,
}

/// Where the guard can open on an earlier line: the changed `if` must be a
/// direct member of a function body or block of the owner, alone on its line.
/// A brace-less parent (`if (a)` on the line above), an `else`, a `case` list
/// or an unparsed owner gives `None`.
fn guard_insertion(
    file: &Path,
    source: &str,
    offset: usize,
    line: &str,
    parts: &GuardThrow<'_>,
) -> Option<Insertion> {
    if source.contains('\r') {
        return None;
    }
    let code = line.get(..line.len() - parts.comment.trim_start_matches([' ', '}', ';']).len())?;
    let code = code.trim_end().to_string();
    // A function or arrow parses as it stands; a method needs its container.
    for (open, close) in [("", ""), ("class __ripr {\n", "\n}"), ("({\n", "\n})")] {
        let wrapped = format!("{open}{source}{close}");
        let shift = open.len();
        let line_shift = open.matches('\n').count();
        let wanted_line = offset + line_shift;
        let code = code.clone();
        let found = parse_on_worker(file, &wrapped, move |file, wrapped, allocator| {
            let parsed = Parser::new(allocator, wrapped, source_type_for(file)).parse();
            if !parsed.errors.is_empty() || parsed.panicked {
                return None;
            }
            let mut finder = GuardFinder {
                source: wrapped,
                line: wanted_line,
                code: &code,
                found: None,
            };
            finder.visit_program(&parsed.program);
            Some(finder.found)
        })
        .ok()
        .flatten();
        if let Some(found) = found {
            return found.and_then(|insertion| {
                Some(Insertion {
                    at: insertion.at.checked_sub(shift)?,
                    ..insertion
                })
            });
        }
    }
    None
}

struct GuardFinder<'s> {
    source: &'s str,
    line: usize,
    code: &'s str,
    found: Option<Insertion>,
}

impl GuardFinder<'_> {
    /// Look for the changed `if` among `statements`, a list opened at `open`.
    fn scan(&mut self, open: u32, statements: &[Statement<'_>]) {
        let mut previous_end = None;
        for statement in statements {
            let span = statement.span();
            let (start, end) = (span.start as usize, span.end as usize);
            if matches!(statement, Statement::IfStatement(_)) && self.is_the_line(start, end) {
                let at = previous_end.unwrap_or(open as usize + 1);
                // The guard must move to an earlier line.
                if self
                    .source
                    .get(at..start)
                    .is_some_and(|between| between.contains('\n'))
                {
                    let ended = self.source.get(..at).is_some_and(|before| {
                        before.ends_with(';') || before.ends_with('{') || before.ends_with('}')
                    });
                    self.found = Some(Insertion {
                        at,
                        needs_semicolon: !ended,
                    });
                }
            }
            previous_end = Some(end);
        }
    }

    fn is_the_line(&self, start: usize, end: usize) -> bool {
        let Some(before) = self.source.get(..start) else {
            return false;
        };
        let line_start = before.rfind('\n').map_or(0, |at| at + 1);
        let tail = self.source.get(end..).unwrap_or_default();
        let tail = tail.split('\n').next().unwrap_or_default().trim_start();
        before.matches('\n').count() == self.line
            && before[line_start..].trim().is_empty()
            && self
                .source
                .get(start..end)
                .is_some_and(|text| text.trim_end_matches(';') == self.code.trim_end_matches(';'))
            && (tail.is_empty() || tail.starts_with("//"))
    }
}

impl<'a> Visit<'a> for GuardFinder<'_> {
    fn visit_function_body(&mut self, body: &FunctionBody<'a>) {
        self.scan(body.span.start, &body.statements);
        walk::walk_function_body(self, body);
    }

    fn visit_block_statement(&mut self, block: &BlockStatement<'a>) {
        self.scan(block.span.start, &block.body);
        walk::walk_block_statement(self, block);
    }
}
