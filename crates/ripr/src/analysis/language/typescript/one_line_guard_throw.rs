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
    BinaryOperator, BindingPattern, BlockStatement, ClassElement, Expression, FormalParameters,
    FunctionBody, IfStatement, LogicalOperator, MethodDefinitionKind, ObjectPropertyKind,
    PropertyKey, PropertyKind, SimpleAssignmentTarget, UnaryOperator, VariableDeclaration,
    VariableDeclarationKind,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;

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
///   ([`assertion_passes`]).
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
    // A CommonJS export in the owner's module can replace the owner itself.
    if rebinds_any(root, &original.file, &classes, &["module", "exports"]) {
        return false;
    }
    let Some((kind, needs)) = original.source_text.as_deref().and_then(|source| {
        line.checked_sub(original.source_start_line())
            .and_then(|offset| guard_runs_first(&original.file, source, offset))
    }) else {
        return false;
    };
    let owner = &view.owner;
    let Some(source) = owner.source_text.as_deref() else {
        return false;
    };
    let source = member_call::without_parameter_modifiers(source, owner);
    let source = source.as_ref();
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
        let member = member
            .as_ref()
            .and_then(|class| member_call::MemberCalls::of(class, test, owner, alias_map, root));
        if owner.class_name.is_some() && member.is_none() {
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
                    assertion.error_payload.as_ref()?,
                    assertion.observed_expression.as_deref()?,
                ))
            })
            .filter(|(payload, observed)| {
                // A call that is not wrapped in a function throws before the
                // matcher runs, and an `async` one only rejects.
                let observed = observed.trim_start();
                match (kind, expects_rejection(payload.kind)) {
                    (ErrorPath::Throws, true) => observed.starts_with("async"),
                    (ErrorPath::Throws, false) => observed.starts_with("()"),
                    (ErrorPath::Rejects, rejection) => rejection && hands_promise_on(observed),
                }
            })
            .filter(|(payload, _)| {
                let old = assertion_passes(&original.file, payload, &old);
                let new = assertion_passes(&original.file, payload, &new);
                matches!((old, new), (Some(old), Some(new)) if old != new)
            })
            .any(|(_, observed)| {
                let calls: Vec<Vec<String>> = match &member {
                    Some(member) => member.arguments(observed).into_iter().collect(),
                    None => names
                        .iter()
                        .filter(|name| {
                            !local_identifier_declared_in_test_body(&test.body_text, name)
                        })
                        .filter_map(|name| sole_owner_call(observed, name, &receivers))
                        .collect(),
                };
                calls.iter().any(|arguments| {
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
                })
            })
            // Last, because it parses the whole test file.
            && !rebinds_any(root, &test.file, &classes, &[])
            // A module mock can replace an own class.
            && !(new.own && !test.mocks_in_file.is_empty())
    })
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
        // Jest and Vitest compare a `toThrow` object by `message` alone.
        Kind::ThrowsObject | Kind::RejectsThrowObject => {
            let pinned = PinnedObject::read(file, expected)?;
            // Vitest never matches such an object with a thrown `Error`.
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
