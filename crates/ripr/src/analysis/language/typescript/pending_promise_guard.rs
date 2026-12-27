//! RIPR-SPEC-0243 rule 9c (#21887): a literal is never equal to the promise
//! an `async` owner returns.
//!
//! `expect(load(50)).toBe("ok")` compares the promise itself with `"ok"`.
//! It fails on every version of `load`, so it does not tell two versions
//! apart, and it is not the exact-value check it is spelled as. The same
//! holds for `assert.strictEqual(load(50), "ok")`, `t.is(load(50), "ok")`,
//! `expect(load(50)).to.equal("ok")` and for `const p = load(50);
//! expect(p).toBe("ok")`.
//!
//! The credit is withdrawn only when all of this is read, not assumed:
//!
//! - the owner is declared `async` (a function, an arrow or a method). A
//!   `Promise<...>` annotation alone does not count, and a decorated method
//!   may be replaced by its decorator;
//! - the assertion's subject is one direct call of that owner, or a local
//!   bound once to it, with no `await`, `.then(..)`, `.resolves` or
//!   `.rejects` between the call and the comparison;
//! - the expected value is a literal, so it cannot itself be a promise.

use super::parse::parse_on_worker;
use super::related_tests::{default_import_owner_locals, method_call_receivers};
use super::*;
use oxc_ast::ast::{
    AssignmentExpression, CallExpression, ChainElement, ClassElement, IdentifierReference,
    IfStatement, MethodDefinitionKind, ObjectProperty, ObjectPropertyKind, ThrowStatement,
    VariableDeclarator,
};
use oxc_ast_visit::{Visit, walk};
use oxc_span::GetSpan;
use oxc_syntax::operator::BinaryOperator;
use std::collections::{HashMap, HashSet};

/// What a call of a function declared `async` returns.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AsyncResult {
    /// `async function f()`, `async () => ..`, `async m() {}`.
    Promise,
    /// `async function* f()`: an iterator, which `await` does not unwrap.
    Iterator,
}

impl AsyncResult {
    fn of(is_async: bool, generator: bool) -> Option<Self> {
        match (is_async, generator) {
            (true, false) => Some(Self::Promise),
            (true, true) => Some(Self::Iterator),
            (false, _) => None,
        }
    }

    /// The `typescript_repair_call_result: ` evidence value.
    pub(super) fn evidence_value(self) -> &'static str {
        match self {
            Self::Promise => "promise",
            Self::Iterator => "async_iterator",
        }
    }
}

/// What a call of `owner` returns when its declaration says `async`; `None`
/// for a synchronous owner and for one whose declaration is not read.
pub(super) fn owner_async_result(
    owner: &TypeScriptOwner,
    sources: Option<&HashMap<PathBuf, String>>,
) -> Option<AsyncResult> {
    if owner.decorated || owner.method_kind != TypeScriptMethodKind::Ordinary {
        return None;
    }
    let text = owner.source_text.as_deref()?;
    let is_method = matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod);
    if text.contains("async")
        && let Some(result) = declared_async(&owner.file, text, is_method)
    {
        return Some(result);
    }
    // The span of a shorthand method of an object literal starts at its
    // parameter list, after the `async` keyword. Read the file for it.
    if is_method || !text.starts_with(['(', '<']) {
        return None;
    }
    let source = sources?.get(&owner.file)?;
    source.contains("async").then_some(())?;
    shorthand_method_async(owner, source, text)
}

/// The owner's own span as a program that parses, one line lower.
fn wrapped_owner(text: &str, is_method: bool) -> String {
    if is_method {
        format!("class Owner {{\n{text}\n}}")
    } else {
        format!("(\n{text}\n)")
    }
}

/// The owner's own span read as one function, arrow or class method.
fn declared_async(file: &Path, text: &str, is_method: bool) -> Option<AsyncResult> {
    let wrapped = wrapped_owner(text, is_method);
    parse_on_worker(file, &wrapped, move |file, source, arena| {
        let tree = Parser::new(arena, source, source_type_for(file)).parse();
        if tree.panicked || !tree.errors.is_empty() {
            return None;
        }
        match tree.program.body.as_slice() {
            [Statement::ExpressionStatement(only)] if !is_method => {
                match only.expression.without_parentheses() {
                    Expression::ArrowFunctionExpression(arrow) => {
                        AsyncResult::of(arrow.r#async, false)
                    }
                    Expression::FunctionExpression(function) => {
                        AsyncResult::of(function.r#async, function.generator)
                    }
                    _ => None,
                }
            }
            [Statement::ClassDeclaration(class)] if is_method => match class.body.body.as_slice() {
                [ClassElement::MethodDefinition(method)]
                    if method.kind == MethodDefinitionKind::Method =>
                {
                    AsyncResult::of(method.value.r#async, method.value.generator)
                }
                _ => None,
            },
            _ => None,
        }
    })
    .ok()
    .flatten()
}

/// The object-literal method named like the owner whose function is `text`.
/// Two such methods that disagree leave the owner unread.
fn shorthand_method_async(
    owner: &TypeScriptOwner,
    source: &str,
    text: &str,
) -> Option<AsyncResult> {
    struct Methods<'s> {
        name: String,
        text: String,
        source: &'s str,
        found: Vec<Option<AsyncResult>>,
    }
    impl<'a> Visit<'a> for Methods<'_> {
        fn visit_object_property(&mut self, property: &ObjectProperty<'a>) {
            if property.method
                && property.key.static_name().as_deref() == Some(self.name.as_str())
                && let Expression::FunctionExpression(function) = &property.value
                && function.span.source_text(self.source) == self.text
            {
                self.found
                    .push(AsyncResult::of(function.r#async, function.generator));
            }
            walk::walk_object_property(self, property);
        }
    }
    let (name, text) = (owner.name.clone(), text.to_owned());
    parse_on_worker(&owner.file, source, move |file, source, arena| {
        let tree = Parser::new(arena, source, source_type_for(file)).parse();
        if tree.panicked {
            return None;
        }
        let mut methods = Methods {
            name,
            text,
            source,
            found: Vec::new(),
        };
        methods.visit_program(&tree.program);
        let first = methods.found.first().copied().flatten()?;
        methods
            .found
            .iter()
            .all(|found| *found == Some(first))
            .then_some(first)
    })
    .ok()
    .flatten()
}

/// The callee of an expression that is one call and nothing around it.
#[derive(Debug, PartialEq, Eq)]
enum DirectCallee {
    /// `load(..)`.
    Name(String),
    /// `receiver.load(..)`, with the receiver as written.
    Member { receiver: String, name: String },
    /// `new Store(..).load(..)`.
    Constructed { class: String, name: String },
}

/// `text` as one un-awaited call. Parentheses and type assertions around it
/// do not change its value; `await`, a member read, `.then(..)` or any other
/// operation does, and yields `None`.
fn direct_callee(file: &Path, text: &str) -> Option<DirectCallee> {
    if !text.contains('(') {
        return None;
    }
    parse_on_worker(file, text, |file, source, arena| {
        let expression = Parser::new(arena, source, source_type_for(file))
            .parse_expression()
            .ok()?;
        let callee = match expression.get_inner_expression() {
            Expression::CallExpression(call) => &call.callee,
            Expression::ChainExpression(chain) => match &chain.expression {
                ChainElement::CallExpression(call) => &call.callee,
                _ => return None,
            },
            _ => return None,
        };
        match callee.get_inner_expression() {
            Expression::Identifier(id) => Some(DirectCallee::Name(id.name.to_string())),
            Expression::StaticMemberExpression(access) => {
                let name = access.property.name.to_string();
                Some(match access.object.get_inner_expression() {
                    Expression::NewExpression(new) => DirectCallee::Constructed {
                        class: new.callee.span().source_text(source).to_string(),
                        name,
                    },
                    object => DirectCallee::Member {
                        receiver: object.span().source_text(source).to_string(),
                        name,
                    },
                })
            }
            _ => None,
        }
    })
    .ok()
    .flatten()
}

/// The spellings by which one test calls the owner.
struct OwnerCallNames {
    names: Vec<String>,
    /// Receivers whose member named like the owner is the owner.
    receivers: Vec<String>,
    /// Classes whose instances' member named like the owner is the owner.
    constructors: Vec<String>,
}

impl OwnerCallNames {
    fn read(
        candidate: &TypeScriptRelatedCandidate<'_>,
        owner: &TypeScriptOwner,
        reexport_index: &ReExportIndex,
        alias_map: Option<&TsAliasMap>,
        workspace_root: Option<&Path>,
    ) -> Self {
        let test = candidate.test;
        if matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod) {
            let calls = method_call_receivers(test, owner, alias_map, workspace_root);
            let (receivers, constructors) =
                calls.map_or_else(Default::default, |calls| (calls.bound, calls.constructors));
            return Self {
                names: Vec::new(),
                receivers,
                constructors,
            };
        }
        let mut names: Vec<String> =
            import_alias_owner_locals(test, owner, alias_map, workspace_root)
                .into_iter()
                .chain(default_import_owner_locals(
                    test,
                    owner,
                    alias_map,
                    workspace_root,
                ))
                .map(str::to_string)
                .collect();
        if related_tests::bare_owner_name_is_owner(
            candidate,
            owner,
            reexport_index,
            alias_map,
            workspace_root,
        ) {
            names.push(owner.name.clone());
        }
        Self {
            names,
            receivers: unshadowed_owner_namespace_receivers(test, owner, alias_map, workspace_root),
            constructors: Vec::new(),
        }
    }

    fn names_owner(&self, callee: &DirectCallee, owner: &str) -> bool {
        match callee {
            DirectCallee::Name(name) => self.names.contains(name),
            DirectCallee::Member { receiver, name } => {
                name == owner && self.receivers.contains(receiver)
            }
            DirectCallee::Constructed { class, name } => {
                name == owner && self.constructors.contains(class)
            }
        }
    }

    /// `true` when `assertion` observes the un-awaited result of the owner,
    /// written in the assertion or held by a local bound once to it.
    fn observes_pending_call(
        &self,
        test: &TypeScriptTest,
        assertion: &TypeScriptAssertion,
        owner: &TypeScriptOwner,
    ) -> bool {
        let Some(observed) = assertion.observed_expression.as_deref() else {
            return false;
        };
        let direct = |text: &str| {
            direct_callee(&test.file, text)
                .is_some_and(|callee| self.names_owner(&callee, &owner.name))
        };
        direct(observed)
            || classifier::observed_local_initializer(test, assertion)
                .is_some_and(|local| direct(&local.text))
    }
}

/// A comparison with a literal that no promise satisfies.
fn pins_a_literal(assertion: &TypeScriptAssertion) -> bool {
    !assertion.settles_subject
        && matches!(assertion.oracle_kind, OracleKind::ExactValue)
        && assertion.error_payload.is_none()
        && assertion.expected_value_or_variant.is_some()
}

/// What the value `assertion` reads holds, for the shape a repair suggests:
/// `pending` for the un-awaited result of `owner`, in the assertion or in a
/// local (`.resolves` waits inside the matcher, so the local itself is still a
/// promise), and `settled` for a local that holds an awaited value. `None` when
/// neither is read. The caller has read the owner as `async`.
pub(super) fn observed_value_state(
    candidate: &TypeScriptRelatedCandidate<'_>,
    assertion: &TypeScriptAssertion,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Option<&'static str> {
    let test = candidate.test;
    let calls = OwnerCallNames::read(candidate, owner, reexport_index, alias_map, workspace_root);
    if calls.observes_pending_call(test, assertion, owner) {
        return Some("pending");
    }
    // `result` and `result.total` both read the local `result`.
    let root = assertion
        .observed_expression
        .as_deref()?
        .trim()
        .split(['.', '['])
        .next()?;
    local_is_settled(test, root).then_some("settled")
}

/// Whether the test-body local `root` holds a value and no promise: the body
/// writes it, and everything written to it is read as a settled value.
///
/// `const { total }: Bill = (await load(5));` and `let r; r = await load(5);`
/// are settled. What a helper, a constructor or a callback returns is not
/// read, and neither is a name that the body never writes.
fn local_is_settled(test: &TypeScriptTest, root: &str) -> bool {
    let root = root.to_string();
    parse_on_worker(&test.file, &test.body_text, move |file, body, arena| {
        let tree = Parser::new(arena, body, source_type_for(file)).parse();
        if tree.panicked || !tree.errors.is_empty() {
            return false;
        }
        let mut writes = LocalWrites::default();
        writes.visit_program(&tree.program);
        let mut seen = HashSet::new();
        let mut pending = vec![root.as_str()];
        while let Some(local) = pending.pop() {
            if !seen.insert(local) {
                continue;
            }
            let mut written = false;
            for (_, value) in writes.values.iter().filter(|(name, _)| *name == local) {
                written = true;
                let Some(locals) = value else {
                    return false;
                };
                pending.extend(locals);
            }
            if !written {
                return false;
            }
        }
        true
    })
    .unwrap_or(false)
}

/// Global functions, and global objects whose methods, return a plain value
/// for plain arguments.
const PLAIN_GLOBALS: [&str; 11] = [
    "String",
    "Number",
    "Boolean",
    "BigInt",
    "parseInt",
    "parseFloat",
    "structuredClone",
    "JSON",
    "Math",
    "Object",
    "Array",
];

/// The locals `value` reads when it is a plain value whenever they are;
/// `None` when it may hold a promise.
fn settled_reads<'a>(value: &Expression<'a>) -> Option<Vec<&'a str>> {
    let mut locals = Vec::new();
    settles(value, &mut locals).then_some(locals)
}

fn settles<'a>(value: &Expression<'a>, locals: &mut Vec<&'a str>) -> bool {
    match value.get_inner_expression() {
        Expression::AwaitExpression(_)
        | Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::RegExpLiteral(_) => true,
        Expression::Identifier(id) => {
            if id.name != "undefined" {
                locals.push(id.name.as_str());
            }
            true
        }
        Expression::TemplateLiteral(template) => template
            .expressions
            .iter()
            .all(|part| settles(part, locals)),
        Expression::UnaryExpression(unary) => settles(&unary.argument, locals),
        Expression::BinaryExpression(binary) => {
            settles(&binary.left, locals) && settles(&binary.right, locals)
        }
        Expression::LogicalExpression(logical) => {
            settles(&logical.left, locals) && settles(&logical.right, locals)
        }
        Expression::ConditionalExpression(choice) => {
            settles(&choice.consequent, locals) && settles(&choice.alternate, locals)
        }
        Expression::StaticMemberExpression(access) => settles(&access.object, locals),
        Expression::ComputedMemberExpression(access) => settles(&access.object, locals),
        Expression::ChainExpression(chain) => match &chain.expression {
            ChainElement::CallExpression(call) => call_settles(call, locals),
            ChainElement::StaticMemberExpression(access) => settles(&access.object, locals),
            ChainElement::ComputedMemberExpression(access) => settles(&access.object, locals),
            _ => false,
        },
        Expression::CallExpression(call) => call_settles(call, locals),
        Expression::ArrayExpression(array) => array.elements.iter().all(|element| {
            element
                .as_expression()
                .is_some_and(|element| settles(element, locals))
        }),
        Expression::ObjectExpression(object) => {
            object.properties.iter().all(|property| match property {
                ObjectPropertyKind::ObjectProperty(property) => settles(&property.value, locals),
                ObjectPropertyKind::SpreadProperty(spread) => settles(&spread.argument, locals),
            })
        }
        _ => false,
    }
}

/// Methods of strings, numbers, arrays and dates that take no callback and
/// return a plain value. A method outside this list may be a client's own and
/// return a promise (`(await makeClient()).get(5)`).
const PLAIN_METHODS: [&str; 30] = [
    "at",
    "charAt",
    "charCodeAt",
    "codePointAt",
    "concat",
    "endsWith",
    "flat",
    "getTime",
    "includes",
    "indexOf",
    "join",
    "lastIndexOf",
    "normalize",
    "padEnd",
    "padStart",
    "repeat",
    "replace",
    "replaceAll",
    "slice",
    "split",
    "startsWith",
    "substring",
    "toFixed",
    "toISOString",
    "toLowerCase",
    "toString",
    "toUpperCase",
    "trim",
    "trimEnd",
    "trimStart",
];

/// A call of a plain global, or of a plain method of a settled value, with
/// settled arguments: `String(r)`, `JSON.stringify(r)`, `r.trim()`.
fn call_settles<'a>(call: &CallExpression<'a>, locals: &mut Vec<&'a str>) -> bool {
    let plain = |callee: &Expression<'a>| {
        matches!(callee.get_inner_expression(), Expression::Identifier(id)
            if PLAIN_GLOBALS.contains(&id.name.as_str()))
    };
    let callee = match call.callee.get_inner_expression() {
        Expression::StaticMemberExpression(access) => {
            plain(&access.object)
                || (PLAIN_METHODS.contains(&access.property.name.as_str())
                    && settles(&access.object, locals))
        }
        callee => plain(callee),
    };
    callee
        && call.arguments.iter().all(|argument| {
            argument
                .as_expression()
                .is_some_and(|argument| settles(argument, locals))
        })
}

/// Every name the test body writes, with the locals the written value reads,
/// or `None` for a value that may hold a promise.
#[derive(Default)]
struct LocalWrites<'a> {
    values: Vec<(&'a str, Option<Vec<&'a str>>)>,
}

/// Array and collection methods that store their arguments in the receiver.
const STORING_METHODS: [&str; 6] = ["push", "unshift", "splice", "fill", "set", "add"];

impl<'a> Visit<'a> for LocalWrites<'a> {
    fn visit_variable_declarator(&mut self, declarator: &VariableDeclarator<'a>) {
        if let Some(init) = &declarator.init {
            let value = settled_reads(init);
            for id in declarator.id.get_binding_identifiers() {
                self.values.push((id.name.as_str(), value.clone()));
            }
        }
        walk::walk_variable_declarator(self, declarator);
    }

    fn visit_assignment_expression(&mut self, assignment: &AssignmentExpression<'a>) {
        struct Targets<'a>(Vec<&'a str>);
        impl<'a> Visit<'a> for Targets<'a> {
            fn visit_identifier_reference(&mut self, id: &IdentifierReference<'a>) {
                self.0.push(id.name.as_str());
            }
        }
        let value = settled_reads(&assignment.right);
        let mut targets = Targets(Vec::new());
        targets.visit_assignment_target(&assignment.left);
        for name in targets.0 {
            self.values.push((name, value.clone()));
        }
        walk::walk_assignment_expression(self, assignment);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        // `rows.push(load(5))` puts a promise in `rows`.
        if let Expression::StaticMemberExpression(access) = call.callee.get_inner_expression()
            && STORING_METHODS.contains(&access.property.name.as_str())
            && let Expression::Identifier(receiver) = access.object.get_inner_expression()
        {
            for argument in &call.arguments {
                let value = argument.as_expression().and_then(settled_reads);
                self.values.push((receiver.name.as_str(), value));
            }
        }
        walk::walk_call_expression(self, call);
    }
}

/// Whether a call of the `async` `owner` at the changed predicate's boundary
/// may reject, so that no awaited value exists to compare there. Only the
/// owner's own text is read: a rejection that a called helper raises is not.
///
/// `if (n >= 50) { throw .. }` rejects for `n == 50`. An owner that throws or
/// rejects on the changed line or after it reads `true`, except the one form
/// that is decided: that only throw is guarded by the changed `if`, and the
/// guard is a single strict comparison, which is false at the boundary. A
/// check before the changed line (`if (n < 0) { throw .. }`) does not depend
/// on it.
pub(super) fn boundary_call_may_reject(
    owner: &TypeScriptOwner,
    line: usize,
    sources: Option<&HashMap<PathBuf, String>>,
) -> bool {
    let Some(text) = owner.source_text.as_deref() else {
        return false;
    };
    // A quick look only; the parsed owner decides.
    if !text.contains("throw") && !text.contains("reject") {
        return false;
    }
    if owner_async_result(owner, sources) != Some(AsyncResult::Promise) {
        return false;
    }
    let Some(changed) = line.checked_sub(owner.source_start_line()) else {
        return true;
    };
    rejections(owner, text, changed).is_none_or(|found| {
        let decided =
            found.throws == 1 && found.rejects == 0 && found.guards == 1 && found.guarded_strictly;
        found.throws + found.rejects > 0 && !decided
    })
}

/// How an owner's own text can reject from its changed line on.
struct Rejections {
    /// The changed line of the parsed text.
    line: std::ops::Range<u32>,
    throws: usize,
    /// Calls of `reject(..)` and of a member named `reject`.
    rejects: usize,
    /// `if` statements whose condition stands on the changed line.
    guards: usize,
    /// The guard is one strict comparison, has no `else`, and holds a throw.
    guarded_strictly: bool,
}

impl<'a> Visit<'a> for Rejections {
    fn visit_throw_statement(&mut self, statement: &ThrowStatement<'a>) {
        self.throws += usize::from(statement.span.start >= self.line.start);
        walk::walk_throw_statement(self, statement);
    }

    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        let name = match call.callee.get_inner_expression() {
            Expression::Identifier(id) => Some(id.name.as_str()),
            Expression::StaticMemberExpression(access) => Some(access.property.name.as_str()),
            _ => None,
        };
        self.rejects += usize::from(name == Some("reject") && call.span.start >= self.line.start);
        walk::walk_call_expression(self, call);
    }

    fn visit_if_statement(&mut self, statement: &IfStatement<'a>) {
        let condition = statement.test.span();
        if condition.start < self.line.end && condition.end > self.line.start {
            self.guards += 1;
            let throws = match &statement.consequent {
                Statement::ThrowStatement(_) => true,
                Statement::BlockStatement(block) => block
                    .body
                    .iter()
                    .any(|inner| matches!(inner, Statement::ThrowStatement(_))),
                _ => false,
            };
            self.guarded_strictly = throws
                && statement.alternate.is_none()
                && matches!(
                    statement.test.get_inner_expression(),
                    Expression::BinaryExpression(comparison) if matches!(
                        comparison.operator,
                        BinaryOperator::LessThan
                            | BinaryOperator::GreaterThan
                            | BinaryOperator::Inequality
                            | BinaryOperator::StrictInequality
                    )
                );
        }
        walk::walk_if_statement(self, statement);
    }
}

/// The throws and rejections `text` holds, and the guard on its line
/// `changed`. `None` when the text does not parse by itself.
fn rejections(owner: &TypeScriptOwner, text: &str, changed: usize) -> Option<Rejections> {
    let is_method = matches!(owner.owner_kind, OwnerKind::Method | OwnerKind::ClassMethod);
    let wrapped = wrapped_owner(text, is_method);
    // The wrapper puts one line before the owner.
    let start: usize = wrapped
        .split_inclusive('\n')
        .take(changed + 1)
        .map(str::len)
        .sum();
    let length = wrapped[start..].find('\n').unwrap_or(0);
    let line = u32::try_from(start).ok()?..u32::try_from(start + length).ok()?;
    parse_on_worker(&owner.file, &wrapped, move |file, source, arena| {
        let tree = Parser::new(arena, source, source_type_for(file)).parse();
        if tree.panicked || !tree.errors.is_empty() {
            return None;
        }
        let mut found = Rejections {
            line,
            throws: 0,
            rejects: 0,
            guards: 0,
            guarded_strictly: false,
        };
        found.visit_program(&tree.program);
        Some(found)
    })
    .ok()
    .flatten()
}

/// The next step for a boundary where the call of `owner` may reject.
pub(super) fn ts_may_reject_next_step(owner: &TypeScriptOwner) -> String {
    format!(
        "TypeScript preview advisory: test `{0}` at the changed boundary. If the call rejects there, assert the rejection with `await expect({0}(..)).rejects.toThrow(..)`; ripr does not credit that check yet, so if a test already has it there is nothing to add. If the call returns there, compare the awaited value exactly.",
        owner.name
    )
}

/// Per-change copies of the related tests that compare the owner's promise
/// with a literal, each with its position in `candidates`. The copies read
/// those assertions `relational_check` / weak. Empty for a synchronous owner.
pub(super) fn ts_pending_promise_demotions(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    sources: Option<&HashMap<PathBuf, String>>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<(usize, TypeScriptTest)> {
    let pinned = |candidate: &TypeScriptRelatedCandidate<'_>| {
        candidate.test.assertions.iter().any(pins_a_literal)
    };
    if !candidates.iter().any(pinned) || owner_async_result(owner, sources).is_none() {
        return Vec::new();
    }
    let mut demoted = Vec::new();
    for (index, candidate) in candidates.iter().enumerate() {
        if !pinned(candidate) {
            continue;
        }
        let calls =
            OwnerCallNames::read(candidate, owner, reexport_index, alias_map, workspace_root);
        let mut test: Option<TypeScriptTest> = None;
        for (position, assertion) in candidate.test.assertions.iter().enumerate() {
            if !pins_a_literal(assertion)
                || !calls.observes_pending_call(candidate.test, assertion, owner)
            {
                continue;
            }
            let copy = test.get_or_insert_with(|| candidate.test.clone());
            if let Some(copy) = copy.assertions.get_mut(position) {
                copy.oracle_kind = OracleKind::RelationalCheck;
                copy.oracle_strength = OracleStrength::Weak;
                copy.oracle_confidence = derive_oracle_confidence(
                    &copy.oracle_strength,
                    &copy.expected_value_or_variant,
                    None,
                );
                copy.loose_literal_pin = false;
                copy.compares_reference_identity = false;
            }
        }
        demoted.extend(test.map(|test| (index, test)));
    }
    demoted
}

/// The sentence a finding carries when a related test compares the owner's
/// promise with a literal.
pub(super) fn ts_pending_promise_missing(
    owner: &TypeScriptOwner,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    demoted: &[(usize, TypeScriptTest)],
    sources: Option<&HashMap<PathBuf, String>>,
) -> Option<String> {
    let (index, test) = demoted.first()?;
    let original = candidates.get(*index)?.test;
    let line = test
        .assertions
        .iter()
        .zip(&original.assertions)
        .find(|(copy, original)| copy.oracle_kind != original.oracle_kind)
        .map(|(copy, _)| copy.line)?;
    if owner_async_result(owner, sources) == Some(AsyncResult::Iterator) {
        return Some(format!(
            "The assertion at {}:{line} compares the async iterator that `{}` returns with a literal. It reads the iterator, not the values it yields, so it does not observe this change; read the yielded values before comparing.",
            normalized_path(&test.file),
            owner.name,
        ));
    }
    Some(format!(
        "The assertion at {}:{line} compares the un-awaited result of the `async` `{}` with a literal. It reads the promise, not the value inside it, so it does not observe this change; `await` the call before comparing.",
        normalized_path(&test.file),
        owner.name,
    ))
}
