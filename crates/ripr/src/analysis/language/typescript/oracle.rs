//! Oracle analysis for the TypeScript preview adapter.

use super::one_value_check::single_value_matcher;
use super::*;

mod assertion_options;
mod unused_callback;

pub(crate) fn oracle_for_matcher(matcher: &str) -> (OracleKind, OracleStrength) {
    match matcher {
        "toBe" | "toEqual" | "toStrictEqual" => (OracleKind::ExactValue, OracleStrength::Strong),
        // Jasmine `toBeTrue()` / `toBeFalse()` pass only for the exact boolean
        // (`=== true` / `=== false`): the same strength as `toBe(true)`.
        "toBeTrue" | "toBeFalse" => (OracleKind::ExactValue, OracleStrength::Strong),
        "toThrow" | "toThrowError" => (OracleKind::BroadError, OracleStrength::Weak),
        "toMatchSnapshot" | "toMatchInlineSnapshot" => {
            (OracleKind::Snapshot, OracleStrength::Medium)
        }
        "toHaveBeenCalled"
        | "toHaveBeenCalledWith"
        | "toHaveBeenCalledTimes"
        | "toHaveBeenLastCalledWith"
        | "toHaveBeenNthCalledWith" => (OracleKind::MockExpectation, OracleStrength::Medium),
        "toBeTruthy" | "toBeFalsy" | "toBeDefined" | "toBeUndefined" | "toBeNull" | "toBeNaN" => {
            (OracleKind::SmokeOnly, OracleStrength::Smoke)
        }
        "toContain"
        | "toMatch"
        | "toBeGreaterThan"
        | "toBeGreaterThanOrEqual"
        | "toBeLessThan"
        | "toBeLessThanOrEqual"
        | "toHaveLength"
        // Jasmine `toHaveSize(n)` is the `toHaveLength` analogue.
        | "toHaveSize"
        | "toHaveProperty"
        // RIPR-SPEC-0249: passes for any instance of the class or a subclass;
        // a predicate change can read it strong (`ts_instance_class_facts`).
        | "toBeInstanceOf"
        // RIPR-SPEC-0250: passes whatever fields the object leaves unlisted;
        // a changed returned field it lists can read strong
        // (`ts_match_object_facts`).
        | "toMatchObject" => (OracleKind::RelationalCheck, OracleStrength::Weak),
        _ => (OracleKind::Unknown, OracleStrength::Unknown),
    }
}

/// Map an AVA / `node:test`-style assertion method (`t.is`, `t.deepEqual`, ...)
/// to an oracle kind + strength. AVA's `t.is(actual, expected)` is the structural
/// equivalent of Jest's `expect(actual).toBe(expected)` — an exact-value
/// discriminator. Negated equality (`t.not(...)`, `t.notDeepEqual(...)`, and
/// tape/node aliases) reaches the value but does not pin the exact expected
/// discriminator, so it stays relational/weak. Unknown methods return `Unknown`
/// (fail-closed): a strong oracle is only credited for an explicitly recognized
/// exact-value form.
pub(crate) fn oracle_for_ava_assertion(method: &str) -> (OracleKind, OracleStrength) {
    match method {
        // Positive equality / deep equality — discriminates an exact value.
        "is" | "equal" | "strictEqual" | "deepEqual" => {
            (OracleKind::ExactValue, OracleStrength::Strong)
        }
        // Negated equality — observes a relationship but not the exact changed
        // value. Keeping this weak prevents non-equality from becoming an
        // exact-value discriminator.
        "not" | "notEqual" | "notStrictEqual" | "notDeepEqual" => {
            (OracleKind::RelationalCheck, OracleStrength::Weak)
        }
        // Truthiness — does not pin the exact changed value. `truthy` / `falsy`
        // / `pass` / `fail` / `assert` are AVA; `ok` / `notOk` are tape.
        "true" | "false" | "truthy" | "falsy" | "pass" | "fail" | "assert" | "ok" | "notOk" => {
            (OracleKind::SmokeOnly, OracleStrength::Smoke)
        }
        // Error assertions — broad until the thrown payload is inspected.
        "throws" | "throwsAsync" | "notThrows" | "notThrowsAsync" => {
            (OracleKind::BroadError, OracleStrength::Weak)
        }
        // Partial / pattern checks.
        "regex" | "notRegex" | "like" | "notLike" => {
            (OracleKind::RelationalCheck, OracleStrength::Weak)
        }
        // AVA `t.snapshot(value)` compares with a stored snapshot (#17566).
        // The stored entry is not read, so like an unresolved
        // `toMatchSnapshot()` it is `snapshot` / medium and never strong.
        // Only a test registered through AVA's own `test` import reads it
        // (see `ava_assertion_from_expression`).
        "snapshot" => (OracleKind::Snapshot, OracleStrength::Medium),
        _ => (OracleKind::Unknown, OracleStrength::Unknown),
    }
}

/// Whether rendered assertion text is a Jest/Vitest rejection matcher. The
/// rendered form may carry the `await` that the packet shape needs (#20219).
pub(crate) fn rendered_call_is_jest_rejection(rendered: &str) -> bool {
    let rendered = rendered.trim_start();
    let rendered = rendered
        .strip_prefix("await ")
        .map_or(rendered, str::trim_start);
    rendered.starts_with("expect(...).rejects.")
}

/// Whether an assertion is written as a Jest-style matcher call
/// (`expect(x).toBe(y)`), so advice may name `toBe` / `toEqual`. `node:assert`,
/// chai and AVA assertions render their own call and are not (#17786).
pub(crate) fn assertion_is_jest_matcher_form(assertion: &TypeScriptAssertion) -> bool {
    match &assertion.rendered_call {
        Some(rendered) => {
            rendered_call_is_jest_rejection(rendered)
                // `expect(x).not.toBeTruthy()`, or a truthiness check read as `toBe`.
                || assertion.matcher.starts_with("toBe") && rendered.starts_with("expect(...).")
        }
        None => !is_execution_context_assertion_matcher(&assertion.matcher),
    }
}

/// The built-in cleanup function a changed line calls as a statement:
/// `clearInterval(id)`, `window.removeEventListener("x", f)`.
fn cleanup_call(line: &str) -> Option<&'static str> {
    const CLEANUPS: [&str; 5] = [
        "cancelAnimationFrame",
        "clearInterval",
        "clearTimeout",
        "clearImmediate",
        "removeEventListener",
    ];
    let callee = line.trim().split('(').next()?;
    let is_path = callee
        .chars()
        .all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | '$' | '.' | '?'));
    let called = callee.rsplit('.').next()?;
    CLEANUPS
        .into_iter()
        .find(|name| is_path && line.contains('(') && *name == called)
}

/// The missing-evidence line for a changed cleanup call whose strongest
/// related check is a spy on something else (#20706). `None` for any other
/// change or check, and when a test names the call, since it may spy on it.
pub(crate) fn cleanup_missing_summary(
    owner_name: &str,
    oracle_kind: &OracleKind,
    probe_family: &ProbeFamily,
    mock_payload_oracle: Option<&str>,
    changed_lines: [Option<&str>; 2],
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> Option<String> {
    if !matches!(oracle_kind, OracleKind::MockExpectation)
        || !matches!(probe_family, ProbeFamily::SideEffect)
    {
        return None;
    }
    let oracle = mock_payload_oracle?;
    let call = changed_lines.into_iter().flatten().find_map(cleanup_call)?;
    let named = candidates
        .iter()
        .any(|candidate| candidate.test.body_text.contains(call));
    (!named).then(|| {
        format!(
            "Related test reaches `{owner_name}`, but `{oracle}` does not name the changed `{call}(...)` call. Check that a test fails when `{call}` is not called, for example by running the cleanup and asserting that nothing fires afterwards."
        )
    })
}

pub(crate) fn weak_oracle_missing_summary(
    owner_name: &str,
    oracle_kind: &OracleKind,
    probe_family: &ProbeFamily,
    mock_payload_oracle: Option<&str>,
    jest_matcher_form: bool,
    error_payload_callback_mismatch: bool,
    error_path_failure_may_be_handled: Option<bool>,
) -> String {
    // A test that already checks for an error, or a mock, keeps the advice
    // that names what its own check lacks (#17576).
    if matches!(probe_family, ProbeFamily::ErrorPath)
        && !error_payload_callback_mismatch
        && !matches!(
            oracle_kind,
            OracleKind::BroadError | OracleKind::ExactErrorVariant | OracleKind::MockExpectation
        )
    {
        return super::throws_advice::error_path_missing_summary(
            owner_name,
            error_path_failure_may_be_handled.unwrap_or(true),
        );
    }
    match oracle_kind {
        OracleKind::Snapshot => format!(
            "Related test reaches `{owner_name}` with snapshot evidence; keep the snapshot as weak preview evidence and add an exact-value assertion for the changed behavior before routing a repair packet."
        ),
        OracleKind::SmokeOnly => format!(
            "Related test reaches `{owner_name}` with a smoke-only oracle; replace or augment the truthiness check with an exact-value assertion for the changed discriminator before routing a repair packet."
        ),
        OracleKind::MockExpectation if matches!(probe_family, ProbeFamily::SideEffect) => {
            mock_payload_oracle.map_or_else(
                || format!(
                    "Related test reaches `{owner_name}` with a mock interaction oracle, but TypeScript preview does not yet establish the changed call payload; keep the item advisory until mock-shape actionability can name the callee, expected arguments, verify command, receipt command, and edit boundaries."
                ),
                |oracle| format!(
                    "Related test reaches `{owner_name}` with bounded mock payload evidence `{oracle}`; keep the item advisory until mock-shape actionability can name verify command, receipt command, evidence refs, and edit boundaries."
                ),
            )
        }
        OracleKind::BroadError if error_payload_callback_mismatch => format!(
            "Related test reaches `{owner_name}` but the error assertion's callback does not call the edited function; keep it weak until the thrown callback exercises `{owner_name}`."
        ),
        OracleKind::BroadError => format!(
            "Related test reaches `{owner_name}` with broad error evidence; keep it weak until TypeScript preview can establish the thrown or rejected payload and emit a bounded error-path repair packet."
        ),
        // #17786: a `node:assert`, chai or AVA test has no `toBe`.
        _ if !jest_matcher_form => format!(
            "Related test reaches `{owner_name}` but the strongest extracted oracle is `{}`; upgrade by adding an exact-value equality assertion from the test's own assertion library, or an error assertion with an exact payload (string, object, or class reference).",
            oracle_kind.as_str()
        ),
        _ => format!(
            "Related test reaches `{owner_name}` but the strongest extracted oracle is `{}`; upgrade by adding an exact-value (`toBe` / `toEqual` / `toStrictEqual`) assertion or a `toThrow` form with an exact payload (string, object, or class reference).",
            oracle_kind.as_str()
        ),
    }
}

pub(crate) fn weak_oracle_recommendation(
    oracle_kind: &OracleKind,
    discriminator: &str,
    mock_payload_oracle: Option<&str>,
) -> String {
    match oracle_kind {
        OracleKind::Snapshot => format!(
            "TypeScript preview advisory: add an exact-value assertion alongside the snapshot for the missing check `{discriminator}`; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
        ),
        OracleKind::SmokeOnly => format!(
            "TypeScript preview advisory: replace or augment the smoke-only assertion with an exact-value assertion for the missing check `{discriminator}`; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
        ),
        OracleKind::MockExpectation => mock_payload_oracle.map_or_else(
                || format!(
                    "TypeScript preview advisory: related mock interaction evidence is present, but mock payloads are not yet a safe check for `{discriminator}`; no actionable repair packet is emitted until mock-shape support can name verify, receipt, evidence refs, and edit boundaries."
                ),
                |oracle| format!(
                    "TypeScript preview advisory: related mock payload evidence `{oracle}` is syntax-bounded for `{discriminator}`, but no actionable repair packet is emitted until verify, receipt, evidence refs, and edit boundaries are available."
                ),
        ),
        OracleKind::BroadError => format!(
            "TypeScript preview advisory: broad error evidence does not establish the missing check `{discriminator}`; add an exact payload to `toThrow` (string, object, or class reference) and no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
        ),
        _ => format!(
            "TypeScript preview advisory: add or strengthen a focused assertion for the missing check `{discriminator}`; no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
        ),
    }
}

/// Walk a list of statements (e.g., a function body) and collect every
/// `expect(actual).matcher(...)` expression statement we recognise. Test
/// discriminators are often guarded by setup branches or cleanup blocks, so
/// this recurses through common control-flow bodies while still staying
/// syntax-only and conservative.
///
/// This form recognises only the Jest/Vitest and AVA shapes; the test
/// extractor uses [`collect_assertions_in_statements_with_bindings`] so a
/// file's imported assertion libraries (#4547) are credited too.
#[cfg(test)]
pub(crate) fn collect_expect_assertions_in_statements(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &SourceText<'_>,
    receiver: Option<&str>,
) -> Vec<TypeScriptAssertion> {
    collect_assertions_in_statements_with_bindings(
        statements,
        source,
        receiver,
        &TypeScriptAssertionBindings::default(),
        false,
    )
}

/// Like [`collect_expect_assertions_in_statements`], but also credits
/// `node:assert` / chai calls made through the file's module-level
/// assertion-library `bindings` (#4547).
pub(crate) fn collect_assertions_in_statements_with_bindings(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &SourceText<'_>,
    receiver: Option<&str>,
    bindings: &TypeScriptAssertionBindings,
    expression_body: bool,
) -> Vec<TypeScriptAssertion> {
    collect_callback_assertions(
        statements,
        source,
        receiver,
        bindings,
        true,
        expression_body,
    )
}

/// A registered test's expression-bodied arrow returns the whole expression.
/// Keep that AST fact distinct from an expression statement in a block, whose
/// promise is discarded. The existing callback reader still admits only its
/// supported returned/awaited forms; this does not walk arbitrary expressions.
pub(crate) fn collect_test_arrow_expression_assertions(
    arrow: &ArrowFunctionExpression<'_>,
    source: &SourceText<'_>,
    receiver: Option<&str>,
    bindings: &TypeScriptAssertionBindings,
) -> Option<Vec<TypeScriptAssertion>> {
    if !arrow.expression {
        return None;
    }
    let [Statement::ExpressionStatement(statement)] = arrow.body.statements.as_slice() else {
        return None;
    };
    // The statement path reads AVA `t.throws`/`t.throwsAsync` payloads only
    // when the receiver is used solely as `t.method(...)`; a concise arrow is
    // the same body, so it gets the same fact.
    let text = statements_text(&arrow.body.statements, source);
    let context = AssertionContext {
        receiver,
        bindings,
        returns_to_runner: true,
        literal_consts: &[],
        projection_scope: &[],
        match_object_consts: &[],
        receiver_named_once: false,
        receiver_only_called: receiver.is_some_and(|name| {
            identifier_occurrences(text, name) == receiver_method_call_occurrences(text, name)
        }),
        returned_to_runner: true,
        expression_body: true,
        table_consts: &[],
    };
    let mut out = Vec::new();
    collect_assertions_in_expression(&statement.expression, true, source, &context, &mut out);
    if let Some(assertion) =
        super::fast_check::assertions_from_expression(&statement.expression, source, bindings, true)
    {
        out.push(assertion);
    }
    Some(out)
}

/// Like [`collect_assertions_in_statements_with_bindings`] for a callback
/// body; `returns_to_runner` is `false` when the callback's return value is
/// discarded (a `forEach` callback), so a `return p.then(...)` inside it
/// floats (RIPR-SPEC-0246 rule 2).
pub(crate) fn collect_callback_assertions(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &SourceText<'_>,
    receiver: Option<&str>,
    bindings: &TypeScriptAssertionBindings,
    returns_to_runner: bool,
    expression_body: bool,
) -> Vec<TypeScriptAssertion> {
    let literal_consts = loose_literal_consts(statements, source);
    let match_object_consts = match_object_consts(statements, source);
    let table_consts = table_loop_consts(statements, source);
    let context = AssertionContext {
        receiver,
        bindings,
        returns_to_runner,
        literal_consts: &literal_consts,
        projection_scope: statements,
        match_object_consts: &match_object_consts,
        receiver_named_once: receiver.is_some_and(|name| {
            identifier_occurrences(statements_text(statements, source), name) == 1
        }),
        receiver_only_called: receiver.is_some_and(|name| {
            let text = statements_text(statements, source);
            identifier_occurrences(text, name) == receiver_method_call_occurrences(text, name)
        }),
        returned_to_runner: false,
        expression_body,
        table_consts: &table_consts,
    };
    let mut out = Vec::new();
    for stmt in statements {
        collect_expect_assertions_in_statement(stmt, source, &context, &mut out);
        if statement_completes_abruptly(stmt)
            || super::environment_gate::exits_on_environment(stmt, source.text())
        {
            break;
        }
    }
    super::fast_check::append_fast_check_assertions(
        statements,
        source,
        bindings,
        returns_to_runner,
        &mut out,
    );
    out
}

/// `true` when control can never fall through `stmt` to the statement after it:
/// an unconditional `return`, `throw`, `break` or `continue`, or a block whose
/// own statements contain one, or a
/// `try` whose finalizer exits or whose block and catch (if any) both exit (#9138). Statements after it in the same list are dead
/// code, so an assertion there never runs and cannot discriminate; collection
/// withholds it, fail closed like a constant-falsy branch (#8714). Conditional
/// exits (`if (x) return;`) are not decidable and keep the later credit.
pub(crate) fn statement_completes_abruptly(stmt: &Statement<'_>) -> bool {
    #[cfg(test)]
    COMPLETION_READS.with(|reads| reads.set(reads.get() + 1));
    match stmt {
        Statement::ReturnStatement(_)
        | Statement::ThrowStatement(_)
        | Statement::BreakStatement(_)
        | Statement::ContinueStatement(_) => true,
        Statement::BlockStatement(block) => block.body.iter().any(statement_completes_abruptly),
        // A decidable `if` runs exactly one branch; an undecidable one exits
        // only when both branches provably do.
        Statement::IfStatement(if_stmt) => match constant_condition_value(&if_stmt.test) {
            Some(true) => statement_completes_abruptly(&if_stmt.consequent),
            Some(false) => if_stmt
                .alternate
                .as_ref()
                .is_some_and(statement_completes_abruptly),
            // Read the `else` first: without one the answer is no, and callers
            // ask again at every nesting level.
            None => if_stmt.alternate.as_ref().is_some_and(|alternate| {
                statement_completes_abruptly(alternate)
                    && statement_completes_abruptly(&if_stmt.consequent)
            }),
        },
        // A finalizer that exits replaces the try completion. Otherwise the
        // block must exit and so must any catch (the catch is the only other
        // way out of the try), unless the block's first statement is a
        // non-throwing exit, which makes the catch unreachable (#9150). A
        // loop or `switch` is never decided here.
        Statement::TryStatement(try_stmt) => {
            try_stmt
                .finalizer
                .as_ref()
                .is_some_and(|finalizer| finalizer.body.iter().any(statement_completes_abruptly))
                || (try_stmt.block.body.iter().any(statement_completes_abruptly)
                    && (try_catch_is_unreachable(try_stmt)
                        || try_stmt.handler.as_ref().is_none_or(|handler| {
                            handler.body.body.iter().any(statement_completes_abruptly)
                        })))
        }
        _ => false,
    }
}

#[cfg(test)]
thread_local! {
    /// Test witness: statements [`statement_completes_abruptly`] has read on
    /// this thread.
    pub(super) static COMPLETION_READS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

/// `true` when the handler is `catch (e) { throw e; }`: its one statement
/// throws the very binding it caught, so the protected body's failure still
/// fails the test (#9685). A bare `catch`, a different thrown value
/// (`throw new Error(...)`), or any other statement keeps the swallow reading.
fn catch_only_rethrows_caught_error(handler: &oxc_ast::ast::CatchClause<'_>) -> bool {
    let Some(caught) = handler
        .param
        .as_ref()
        .and_then(|param| super::owners::binding_identifier_name(&param.pattern))
    else {
        return false;
    };
    let [Statement::ThrowStatement(throw_stmt)] = handler.body.body.as_slice() else {
        return false;
    };
    matches!(
        throw_stmt.argument.get_inner_expression(),
        Expression::Identifier(thrown) if thrown.name == caught
    )
}

/// `true` when the `try` block's first statement is a non-throwing exit, so
/// nothing can throw into its `catch` and the handler body is dead code
/// (#9150). Collection and the conditional-credit walker skip such a handler.
pub(crate) fn try_catch_is_unreachable(try_stmt: &oxc_ast::ast::TryStatement<'_>) -> bool {
    try_stmt
        .block
        .body
        .first()
        .is_some_and(statement_is_non_throwing_exit)
}

/// `true` for a statement that leaves its block without throwing and without
/// evaluating anything that could throw: a bare `return;`, a `return` of a
/// plain literal, `break` or `continue` (#9150). As the FIRST statement of a
/// `try` block nothing can throw into the `catch` first, so the `catch` can
/// never run. Anything else (`return f();`, `throw`, a call before the exit)
/// stays undecidable and keeps the fail-closed catch requirement.
fn statement_is_non_throwing_exit(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::BreakStatement(_) | Statement::ContinueStatement(_) => true,
        Statement::ReturnStatement(ret) => ret.argument.as_ref().is_none_or(|argument| {
            matches!(
                argument,
                Expression::BooleanLiteral(_)
                    | Expression::NumericLiteral(_)
                    | Expression::StringLiteral(_)
                    | Expression::NullLiteral(_)
            )
        }),
        _ => false,
    }
}

/// `true` when the statement list collects at least one assertion under
/// generic runner-global bindings. `detect_conditional_assertion_credit`
/// probes branch bodies with this instead of comparing first/last lines
/// (#8714 review): a line-range check credits `if (flag) {} expect(...)`
/// when the empty branch and the assertion share one line, while the probe
/// reads the branch body's real collected content. Generic bindings
/// under-disclose (a receiver-scoped AVA assertion is not probed) rather
/// than over-credit; callers keep the extracted-assertions pre-check so the
/// disclosure never fires where nothing was credited.
pub(crate) fn statements_collect_assertion_probe(
    statements: &[Statement<'_>],
    source: &SourceText<'_>,
) -> bool {
    statements_collect_assertion_probe_with(
        statements,
        source,
        &TypeScriptAssertionBindings::default(),
    )
}

/// [`statements_collect_assertion_probe`] under the file's own assertion
/// bindings, so a `node:assert` or chai body is probed too (#17987).
pub(crate) fn statements_collect_assertion_probe_with(
    statements: &[Statement<'_>],
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
) -> bool {
    let context = AssertionContext {
        receiver: None,
        bindings,
        returns_to_runner: false,
        literal_consts: &[],
        projection_scope: &[],
        match_object_consts: &[],
        receiver_named_once: false,
        receiver_only_called: false,
        returned_to_runner: false,
        expression_body: false,
        table_consts: &[],
    };
    let mut probe = Vec::new();
    for stmt in statements {
        collect_expect_assertions_in_statement(stmt, source, &context, &mut probe);
        if (statement_completes_abruptly(stmt)
            || super::environment_gate::exits_on_environment(stmt, source.text()))
            && probe.is_empty()
        {
            return false;
        }
        if !probe.is_empty() {
            return true;
        }
    }
    false
}

/// What a test body's assertions may be made through: the AVA-style callback
/// receiver (`t`) and the file's imported assertion libraries.
pub(crate) struct AssertionContext<'a> {
    receiver: Option<&'a str>,
    bindings: &'a TypeScriptAssertionBindings,
    /// Whether a `return` here hands its value to the test runner.
    returns_to_runner: bool,
    /// The test body's top-level literal `const`s a loose equality may read
    /// (RIPR-SPEC-0247 rule 2). Empty inside a nested statement, where a
    /// block could redeclare the name.
    literal_consts: &'a [LooseLiteralConst],
    /// Rule 9b resolves simple consts only in this direct callback body.
    projection_scope: &'a [Statement<'a>],
    /// The test body's top-level object `const`s a `toMatchObject` argument
    /// may read (RIPR-SPEC-0250 rule 1). Empty inside a nested statement.
    match_object_consts: &'a [MatchObjectConst],
    /// Whether the receiver (`done`) is named exactly once in the whole test
    /// body, so the one call that settles the test is the one a credited
    /// callback holds (RIPR-SPEC-0246 rule 9).
    receiver_named_once: bool,
    /// Whether every mention of the receiver is a `receiver.method(...)` call,
    /// so nothing shadows it or replaces one of its matchers.
    receiver_only_called: bool,
    /// Whether the expression under inspection is a `return` argument the
    /// test runner awaits.
    returned_to_runner: bool,
    /// Whether this is the single implicit-return statement of an
    /// expression-bodied arrow (`() => expect(p).resolves.toBe(x)`), whose
    /// value the runner awaits. Empty (`false`) inside a nested statement.
    expression_body: bool,
    /// The test body's top-level literal table `const`s a `for...of` loop may
    /// read (RIPR-SPEC-0243 rule 11). Empty inside a nested statement.
    table_consts: &'a [TableConst],
}

impl<'a> AssertionContext<'a> {
    /// This context for the argument of a `return`, which the runner awaits
    /// when the callback hands its value over.
    fn returning(&self) -> AssertionContext<'a> {
        AssertionContext {
            returned_to_runner: self.returns_to_runner,
            expression_body: false,
            literal_consts: self.literal_consts,
            projection_scope: self.projection_scope,
            match_object_consts: self.match_object_consts,
            table_consts: self.table_consts,
            ..self.nested()
        }
    }

    /// This context for a statement nested in a block, loop, branch or
    /// `try`, which no longer reads the body's literal `const`s.
    fn nested(&self) -> AssertionContext<'a> {
        AssertionContext {
            receiver: self.receiver,
            bindings: self.bindings,
            returns_to_runner: self.returns_to_runner,
            literal_consts: &[],
            projection_scope: &[],
            match_object_consts: &[],
            receiver_named_once: self.receiver_named_once,
            receiver_only_called: self.receiver_only_called,
            returned_to_runner: false,
            expression_body: false,
            table_consts: &[],
        }
    }
}

/// Try chai's BDD `expect(...).to.equal(...)` shape (only when the file binds
/// chai's `expect`), the Jest `expect(...).matcher(...)` shape, then — when the
/// test exposes an AVA-style callback receiver (`t`) — the `t.is(...)` shape,
/// and finally a `node:assert` / chai `assert` call through an imported
/// binding.
fn assertion_from_expression_any(
    expr: &Expression<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
) -> Option<TypeScriptAssertion> {
    // `expect_assertion_from_expression` reads a bare `expect` only when the
    // runner's own is reachable, and Vitest's `test.for` context on its own.
    chai_expect_assertion_from_expression(expr, source, context)
        .or_else(|| expect_assertion_from_expression(expr, source, context))
        .or_else(|| {
            context.receiver.and_then(|r| {
                ava_assertion_from_expression(
                    expr,
                    source,
                    context.bindings,
                    r,
                    context.bindings.ava_runner && context.receiver_only_called,
                    context.returned_to_runner,
                    context.projection_scope,
                )
            })
        })
        .or_else(|| {
            context
                .receiver
                .and_then(|r| node_test_context_assert_assertion(expr, source, r, context))
        })
        .or_else(|| module_assert_assertion_from_expression(expr, source, context))
}

fn collect_assertions_in_expression(
    expression: &Expression<'_>,
    returned: bool,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
    out: &mut Vec<TypeScriptAssertion>,
) {
    if let Some(mut assertion) = assertion_from_expression_any(expression, source, context) {
        attach_match_object_const(&mut assertion, expression, context);
        out.push(assertion);
    } else {
        collect_nested_callback_assertions(expression, returned, source, context, out);
    }
}

pub(crate) fn collect_expect_assertions_in_statement(
    stmt: &Statement<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
    out: &mut Vec<TypeScriptAssertion>,
) {
    let nested = context.nested();
    match stmt {
        Statement::BlockStatement(block) => {
            collect_expect_assertions_from_statement_vec(&block.body, source, &nested, out);
        }
        Statement::ExpressionStatement(expr_stmt) => {
            // A floating `expect(p).resolves.toBe(x)` / `.rejects.toThrow()`
            // statement (no `await`, no `return`) leaves its promise to
            // settle after the test body ends, so its failure cannot fail the
            // test: no discriminator (fail closed, like a floating `.then`).
            if !context.expression_body && is_floating_promise_assertion(&expr_stmt.expression) {
                return;
            }
            collect_assertions_in_expression(&expr_stmt.expression, false, source, context, out);
        }
        Statement::ReturnStatement(return_stmt) => {
            if let Some(argument) = &return_stmt.argument {
                let returning = context.returning();
                // A `.resolves` / `.rejects` matcher returned inside a callback
                // whose value is discarded (`forEach`) is not runner-bound (#8933).
                if !returning.returned_to_runner
                    && !returning.expression_body
                    && is_floating_promise_assertion(argument)
                {
                    collect_nested_callback_assertions(argument, false, source, context, out);
                } else if let Some(mut assertion) =
                    assertion_from_expression_any(argument, source, &returning)
                {
                    attach_match_object_const(&mut assertion, argument, context);
                    out.push(assertion);
                } else {
                    collect_nested_callback_assertions(
                        argument,
                        context.returns_to_runner,
                        source,
                        context,
                        out,
                    );
                }
            }
        }
        Statement::IfStatement(if_stmt) => {
            match constant_condition_value(&if_stmt.test) {
                // #8714: a constant-falsy condition never runs its consequent
                // (`if (false) { ... }`, a common way to disable a check), so
                // assertions there can never discriminate and are withheld,
                // fail closed like a swallowed try body. The alternate runs
                // instead and keeps collection.
                Some(false) => {
                    if let Some(alternate) = &if_stmt.alternate {
                        collect_expect_assertions_in_statement(alternate, source, &nested, out);
                    }
                }
                // A constant-truthy condition always runs its consequent; the
                // alternate is the dead branch.
                Some(true) => {
                    collect_expect_assertions_in_statement(
                        &if_stmt.consequent,
                        source,
                        &nested,
                        out,
                    );
                }
                // An unevaluated condition keeps the deliberate setup-branch
                // recursion; `detect_conditional_assertion_credit` discloses
                // the caveat at the analysis level (#8714).
                // #17987: a condition on the process environment withholds
                // a one-armed assertion (`environment_gate`).
                None if super::environment_gate::collect_environment_if(
                    if_stmt, source, &nested, out,
                ) => {}
                None => {
                    collect_expect_assertions_in_statement(
                        &if_stmt.consequent,
                        source,
                        &nested,
                        out,
                    );
                    if let Some(alternate) = &if_stmt.alternate {
                        collect_expect_assertions_in_statement(alternate, source, &nested, out);
                    }
                }
            }
        }
        Statement::DoWhileStatement(do_while) => {
            // A do-while body runs at least once even under a falsy test, so
            // no constant-condition guard applies here (#8714).
            collect_expect_assertions_in_statement(&do_while.body, source, &nested, out);
        }
        Statement::WhileStatement(while_stmt)
            if constant_condition_value(&while_stmt.test) != Some(false) =>
        {
            collect_expect_assertions_in_statement(&while_stmt.body, source, &nested, out);
        }
        Statement::ForStatement(for_stmt) => {
            let constantly_dead =
                for_stmt.test.as_ref().and_then(constant_condition_value) == Some(false);
            if !constantly_dead {
                collect_expect_assertions_in_statement(&for_stmt.body, source, &nested, out);
            }
        }
        Statement::ForInStatement(for_in) => {
            collect_expect_assertions_in_statement(&for_in.body, source, &nested, out);
        }
        // #17987: a loop over an empty array literal never runs its body.
        Statement::ForOfStatement(for_of)
            if super::environment_gate::is_empty_array_literal(&for_of.right) => {}
        Statement::ForOfStatement(for_of) => {
            if let Some(rows) = table_loop_assertions(
                for_of,
                source,
                context.bindings,
                context.returns_to_runner,
                context.table_consts,
            ) {
                out.extend(rows);
            } else {
                collect_expect_assertions_in_statement(&for_of.body, source, &nested, out);
            }
        }
        Statement::LabeledStatement(labeled) => {
            collect_expect_assertions_in_statement(&labeled.body, source, &nested, out);
        }
        Statement::SwitchStatement(switch_stmt)
            if super::environment_gate::collect_environment_switch(
                switch_stmt,
                source,
                &nested,
                out,
            ) => {}
        Statement::SwitchStatement(switch_stmt) => {
            for case in &switch_stmt.cases {
                collect_expect_assertions_from_statement_vec(
                    &case.consequent,
                    source,
                    &nested,
                    out,
                );
            }
        }
        Statement::TryStatement(try_stmt) => {
            // A handler can swallow a synchronous assertion failure or an
            // awaited matcher rejection. Without proving that it rethrows,
            // the protected body cannot supply a discriminator (#8242). A
            // handler whose only statement rethrows the caught error passes
            // the failure through, so the body keeps its discriminators
            // (#9685). A
            // finalizer that can return, throw, or break/continue out of the
            // try replaces the body's and handler's completion, discarding
            // their failure, so neither supplies one either (#8508). The
            // finalizer's own assertions stay independent.
            let finalizer_replaces = try_stmt
                .finalizer
                .as_ref()
                .is_some_and(|finalizer| finalizer_can_replace_completion(&finalizer.body));
            if try_stmt
                .handler
                .as_ref()
                .is_none_or(|handler| catch_only_rethrows_caught_error(handler))
                && !finalizer_replaces
            {
                collect_expect_assertions_from_statement_vec(
                    &try_stmt.block.body,
                    source,
                    &nested,
                    out,
                );
            }
            if let Some(handler) = &try_stmt.handler
                && !finalizer_replaces
                && !try_catch_is_unreachable(try_stmt)
            {
                collect_expect_assertions_from_statement_vec(
                    &handler.body.body,
                    source,
                    &nested,
                    out,
                );
            }
            if let Some(finalizer) = &try_stmt.finalizer {
                collect_expect_assertions_from_statement_vec(&finalizer.body, source, &nested, out);
            }
        }
        Statement::WithStatement(with_stmt) => {
            collect_expect_assertions_in_statement(&with_stmt.body, source, &nested, out);
        }
        _ => {}
    }
}

/// An un-awaited `expect(...).resolves...` / `.rejects...` assertion
/// expression statement. `await expect(...)` (also parenthesised) is the
/// evident awaiting; a `return` argument and an expression-bodied arrow are
/// handled by the callers. `void expect(...)` is not a call expression and
/// never reaches the assertion reader.
fn is_floating_promise_assertion(expr: &Expression<'_>) -> bool {
    let Expression::CallExpression(call) = expr.get_inner_expression() else {
        return false;
    };
    let Some(member) = call.callee.as_member_expression() else {
        return false;
    };
    expect_assertion_chain(member.object().get_inner_expression())
        .is_some_and(|(_, async_modifier, _)| async_modifier.is_some())
}

/// Jump targets open while walking a finalizer, so a `break`/`continue` that
/// stays inside the finalizer is told apart from one that leaves the `try`.
#[derive(Default)]
struct FinalizerJumpScope<'s> {
    loops: usize,
    breakables: usize,
    labels: Vec<&'s str>,
}

/// Whether a `finally` block can replace the completion of its `try`: any
/// `return` or `throw` outside a nested function, or a `break`/`continue`
/// whose target lies outside the block. Deliberately over-approximate (a
/// `throw` caught inside the finalizer still counts): the answer only
/// withholds oracle credit, never grants it (#8508).
fn finalizer_can_replace_completion(statements: &[Statement<'_>]) -> bool {
    let mut scope = FinalizerJumpScope::default();
    statements
        .iter()
        .any(|stmt| statement_can_replace_completion(stmt, &mut scope))
}

fn statement_can_replace_completion<'s>(
    stmt: &'s Statement<'_>,
    scope: &mut FinalizerJumpScope<'s>,
) -> bool {
    match stmt {
        Statement::ReturnStatement(_) | Statement::ThrowStatement(_) => true,
        Statement::BreakStatement(jump) => match &jump.label {
            Some(label) => !scope.labels.contains(&label.name.as_str()),
            None => scope.breakables == 0,
        },
        Statement::ContinueStatement(jump) => match &jump.label {
            Some(label) => !scope.labels.contains(&label.name.as_str()),
            None => scope.loops == 0,
        },
        Statement::BlockStatement(block) => block
            .body
            .iter()
            .any(|stmt| statement_can_replace_completion(stmt, scope)),
        Statement::IfStatement(if_stmt) => {
            statement_can_replace_completion(&if_stmt.consequent, scope)
                || if_stmt
                    .alternate
                    .as_ref()
                    .is_some_and(|alternate| statement_can_replace_completion(alternate, scope))
        }
        Statement::DoWhileStatement(inner) => in_loop(scope, &inner.body),
        Statement::WhileStatement(inner) => in_loop(scope, &inner.body),
        Statement::ForStatement(inner) => in_loop(scope, &inner.body),
        Statement::ForInStatement(inner) => in_loop(scope, &inner.body),
        Statement::ForOfStatement(inner) => in_loop(scope, &inner.body),
        Statement::LabeledStatement(labeled) => {
            scope.labels.push(labeled.label.name.as_str());
            let escapes = statement_can_replace_completion(&labeled.body, scope);
            scope.labels.pop();
            escapes
        }
        Statement::SwitchStatement(switch_stmt) => {
            scope.breakables += 1;
            let escapes = switch_stmt.cases.iter().any(|case| {
                case.consequent
                    .iter()
                    .any(|stmt| statement_can_replace_completion(stmt, scope))
            });
            scope.breakables -= 1;
            escapes
        }
        Statement::TryStatement(try_stmt) => {
            try_stmt
                .block
                .body
                .iter()
                .any(|stmt| statement_can_replace_completion(stmt, scope))
                || try_stmt.handler.as_ref().is_some_and(|handler| {
                    handler
                        .body
                        .body
                        .iter()
                        .any(|stmt| statement_can_replace_completion(stmt, scope))
                })
                || try_stmt.finalizer.as_ref().is_some_and(|finalizer| {
                    finalizer
                        .body
                        .iter()
                        .any(|stmt| statement_can_replace_completion(stmt, scope))
                })
        }
        Statement::WithStatement(with_stmt) => {
            statement_can_replace_completion(&with_stmt.body, scope)
        }
        _ => false,
    }
}

/// A loop-local break or continue still reaches the code after the loop.
/// A return, throw or jump to an enclosing label can bypass that code.
pub(super) fn loop_body_can_skip_following_code(body: &Statement<'_>) -> bool {
    in_loop(&mut FinalizerJumpScope::default(), body)
}

fn in_loop<'s>(scope: &mut FinalizerJumpScope<'s>, body: &'s Statement<'_>) -> bool {
    scope.loops += 1;
    scope.breakables += 1;
    let escapes = statement_can_replace_completion(body, scope);
    scope.loops -= 1;
    scope.breakables -= 1;
    escapes
}

/// RIPR-SPEC-0250 rule 1: a Jest `toMatchObject(<name>)` whose argument
/// names one of the body's [`MatchObjectConst`]s reads that literal object.
fn attach_match_object_const(
    assertion: &mut TypeScriptAssertion,
    expr: &Expression<'_>,
    context: &AssertionContext<'_>,
) {
    if assertion.matcher == "toMatchObject"
        && assertion.expected_value_or_variant.is_none()
        && assertion.error_payload.is_none()
    {
        assertion.expected_object_const =
            match_object_const_argument(context.match_object_consts, expr);
    }
}

/// RIPR-SPEC-0246 rule 2: the three nested callbacks whose assertions run
/// before the test settles, read as the test's own assertions.
/// - `[<literal>, ...].forEach((v) => body)`: one case per element, `v`
///   replaced by the element, as RIPR-SPEC-0243 rule 11 reads a table row.
/// - `return p.then((v) => body)` / `await p.then(...)`: the runner awaits
///   the promise, so the body runs with `v` replaced by `(p)`, the value the
///   assertion observes.
/// - `await t.test(name, [options,] (t2) => body)` on the test's own
///   receiver: node:test runs the awaited subtest inside the test.
///
/// Anything else, a callback that is not awaited or returned, or one the row
/// reader refuses, collects nothing (fail closed).
fn collect_nested_callback_assertions(
    expr: &Expression<'_>,
    returned: bool,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
    out: &mut Vec<TypeScriptAssertion>,
) {
    let (expr, awaited) = match expr.get_inner_expression() {
        Expression::AwaitExpression(await_expr) => {
            (await_expr.argument.get_inner_expression(), true)
        }
        other => (other, false),
    };
    let Expression::CallExpression(call) = expr else {
        return;
    };
    if !awaited && !returned {
        collect_done_callback_assertions(call, source, context, out);
    }
    if (awaited || returned)
        && let Some(polled) = super::wait_for::polled_callback(call, &context.bindings.wait_for)
    {
        // `waitFor` awaits a promise its callback returns, so a returned
        // assertion is not floating here.
        let body = AssertionContext {
            returns_to_runner: true,
            expression_body: polled.expression,
            ..context.nested()
        };
        let mut polled_assertions = Vec::new();
        for statement in polled.settled_statements() {
            collect_expect_assertions_in_statement(
                statement,
                source,
                &body,
                &mut polled_assertions,
            );
        }
        out.extend(
            polled_assertions
                .into_iter()
                .filter(|assertion| context.bindings.wait_for.settles(assertion)),
        );
        return;
    }
    let Some(member) = call.callee.as_member_expression() else {
        return;
    };
    let Some(method) = member.static_property_name() else {
        return;
    };
    let text: &str = source;
    match method {
        "forEach" => {
            let [callback] = call.arguments.as_slice() else {
                return;
            };
            // `forEach` does not await an async callback: its failures
            // reject a promise nobody waits for.
            if callback_is_async_or_generator(callback) {
                return;
            }
            let Expression::ArrayExpression(array) = member.object().get_inner_expression() else {
                return;
            };
            if array.elements.is_empty() || array.elements.len() > 64 {
                return;
            }
            let mut rows = Vec::new();
            for element in &array.elements {
                // An element naming a top-level primitive `const` declared
                // before the call reads as that literal.
                if let Some(Expression::Identifier(ident)) = element
                    .as_expression()
                    .map(Expression::get_inner_expression)
                    && let Some(cell) = context
                        .literal_consts
                        .iter()
                        .find_map(|known| known.row_cell(&ident.name, call.span.start))
                {
                    rows.push(vec![cell.to_string()]);
                    continue;
                }
                let Some(cell) = element.as_expression().filter(|cell| is_literal_cell(cell))
                else {
                    return;
                };
                let span = cell.span();
                // A cell spanning lines would shift the re-parsed
                // assertion lines (as `literal_table_rows` refuses).
                let Some(cell_text) = text
                    .get(span.start as usize..span.end as usize)
                    .filter(|cell_text| !cell_text.contains(['\n', '\r']))
                else {
                    return;
                };
                rows.push(vec![cell_text.to_string()]);
            }
            if let Some(assertions) =
                callback_case_assertions(callback, &rows, source, context.bindings, false)
            {
                out.extend(assertions);
            }
        }
        "then" if returned || awaited => {
            // A rejection handler can swallow the changed behavior.
            let [callback] = call.arguments.as_slice() else {
                return;
            };
            // A generator callback only creates an iterator when invoked:
            // its body never runs, so it cannot supply assertion credit.
            if callback_is_generator(callback) {
                return;
            }
            let span = member.object().span();
            let Some(receiver) = text.get(span.start as usize..span.end as usize) else {
                return;
            };
            // A multi-line receiver, or an earlier promise step that may
            // replace the owner's value, is not substituted. The step is
            // matched as a whole word so a computed `["then"]` member is
            // refused too; an argument named `then` is a refused miss.
            if receiver.contains(['\n', '\r'])
                || receiver
                    .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
                    .any(|word| matches!(word, "then" | "catch" | "finally"))
                || receiver_chain_has_computed_member(member.object())
            {
                return;
            }
            if let Some(statements) = function_body_statements_from_argument(callback) {
                // `var` escapes nested blocks to the callback's function
                // scope. The lexical block intervals below cannot prove it
                // independent. Reuse the AST hoist walk, which skips nested
                // function bodies; block functions keep their existing rules.
                let mut hoisted = Vec::new();
                for statement in statements {
                    super::tests_extract::collect_hoisted_names(
                        statement,
                        &mut hoisted,
                        context.bindings.block_functions_are_lexical,
                    );
                }
                if receiver_identifiers(receiver)
                    .any(|name| hoisted.iter().any(|binding| binding == name))
                {
                    return;
                }
            }
            // A named function expression binds its own name inside its body,
            // so `.then(function total() { ... })` rebinds a receiver that
            // calls `total` to the callback itself, not the owner.
            if let Some(name) = callback_function_expression_name(callback)
                && receiver_identifiers(receiver).any(|identifier| identifier == name)
            {
                return;
            }
            if let Some(body) = callback_body_text(callback, text) {
                // Substitution happens at parameter uses. A receiver binding
                // in an independent nested block cannot capture those uses,
                // nor a direct receiver reference outside that block.
                let parameter_uses = first_plain_parameter(callback)
                    .map(|name| scan_body_lexical_facts(body, name).uses)
                    .unwrap_or_default();
                if receiver_identifiers(receiver).any(|name| {
                    let scan = scan_body_lexical_facts(body, name);
                    scan.uses.iter().chain(&parameter_uses).any(|offset| {
                        scan.declarations.iter().any(|declaration| {
                            declaration_scope_binds(
                                declaration
                                    .scope
                                    .and_then(|frame| scan.scopes.get(frame).copied()),
                                *offset,
                            )
                        })
                    })
                }) {
                    return;
                }
            }
            if callback_parameter_count(callback) == Some(0) {
                if let Some(statements) = function_body_statements_from_argument(callback) {
                    // An expression-bodied arrow returns its assertion to the
                    // awaited chain, so it is not floating.
                    let body = AssertionContext {
                        expression_body: callback_is_expression_arrow(callback),
                        ..context.nested()
                    };
                    collect_expect_assertions_from_statement_vec(statements, source, &body, out);
                }
            } else if let Some(assertions) = callback_case_assertions(
                callback,
                &[vec![format!("({receiver})")]],
                source,
                context.bindings,
                true,
            ) {
                // The parameter holds the settled value, not the promise the
                // substituted receiver text spells (rule 9c).
                let settled = format!("({receiver})");
                out.extend(assertions.into_iter().map(|mut assertion| {
                    assertion.settles_subject |= assertion
                        .observed_expression
                        .as_deref()
                        .is_some_and(|observed| observed.contains(&settled));
                    assertion
                }));
            }
        }
        // RIPR-SPEC-0243 rule 16: an awaited or returned Playwright
        // `test.step(name, [options,] body)` runs `body` inside the test and
        // rejects with its failure.
        "step" if awaited || returned => {
            let Expression::Identifier(object) = member.object().get_inner_expression() else {
                return;
            };
            if !context
                .bindings
                .playwright_tests
                .iter()
                .any(|local| local == object.name.as_str())
            {
                return;
            }
            let Some((callback, leading)) = call.arguments.split_last() else {
                return;
            };
            if leading.is_empty() || leading.len() > 2 || callback_is_generator(callback) {
                return;
            }
            if let Some(statements) = function_body_statements_from_argument(callback) {
                collect_expect_assertions_from_statement_vec(
                    statements,
                    source,
                    &context.nested(),
                    out,
                );
            }
        }
        "test" if awaited => {
            let Expression::Identifier(object) = member.object().get_inner_expression() else {
                return;
            };
            if context.receiver != Some(object.name.as_str()) {
                return;
            }
            let Some((callback, leading)) = call.arguments.split_last() else {
                return;
            };
            // A name, then at most an options object that does not skip or
            // mark the subtest todo (a todo failure does not fail the parent).
            if leading.is_empty()
                || leading.len() > 2
                || !leading
                    .iter()
                    .enumerate()
                    .all(|(index, argument)| subtest_leading_argument_runs(argument, index == 0))
            {
                return;
            }
            let Some(statements) = function_body_statements_from_argument(callback) else {
                return;
            };
            let literal_consts = loose_literal_consts(statements, source);
            let match_object_consts = match_object_consts(statements, source);
            let table_consts = table_loop_consts(statements, source);
            let subtest = AssertionContext {
                receiver: first_plain_parameter(callback),
                bindings: context.bindings,
                returns_to_runner: true,
                literal_consts: &literal_consts,
                projection_scope: statements,
                match_object_consts: &match_object_consts,
                receiver_named_once: false,
                receiver_only_called: false,
                returned_to_runner: false,
                expression_body: false,
                table_consts: &table_consts,
            };
            collect_expect_assertions_from_statement_vec(statements, source, &subtest, out);
        }
        _ => {}
    }
}

/// `true` when the receiver's member chain has a computed step
/// (`p["th" + "en"](...)`): its name cannot be read, so it may be a promise
/// step that replaces the owner's value. Array literals in call arguments
/// are not on the chain and stay allowed.
fn receiver_chain_has_computed_member(receiver: &Expression<'_>) -> bool {
    let mut expr = receiver.get_inner_expression();
    loop {
        expr = match expr {
            Expression::ComputedMemberExpression(_) => return true,
            Expression::CallExpression(call) => call.callee.get_inner_expression(),
            Expression::StaticMemberExpression(member) => member.object.get_inner_expression(),
            Expression::PrivateFieldExpression(member) => member.object.get_inner_expression(),
            Expression::ChainExpression(chain) => match &chain.expression {
                oxc_ast::ast::ChainElement::ComputedMemberExpression(_) => return true,
                oxc_ast::ast::ChainElement::CallExpression(call) => {
                    call.callee.get_inner_expression()
                }
                oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                    member.object.get_inner_expression()
                }
                oxc_ast::ast::ChainElement::PrivateFieldExpression(member) => {
                    member.object.get_inner_expression()
                }
                _ => return true,
            },
            Expression::AwaitExpression(_) => return true,
            _ => return false,
        };
    }
}

/// RIPR-SPEC-0246 rule 9: the assertions of a callback handed to a call in a
/// test that takes a `done` callback, read as the test's own when the
/// callback must settle the test.
///
/// The test callback's first parameter (`done`) is called with no arguments
/// as a top-level statement of the callback, after only expression and
/// declaration statements. A runner cannot pass the test unless that call
/// runs, and the statements before it either finish or throw, so every
/// assertion among them has to hold for the test to pass. A callback the
/// callee never invokes times out instead of passing.
///
/// Refused (fail closed, nothing collected): an `async` or generator
/// callback, a `done` that takes arguments or sits behind a branch, a
/// `return`, `throw`, `if`, `try` or loop before it, a callback parameter or
/// declaration that shadows `done`, and a test without a callback parameter.
fn collect_done_callback_assertions(
    call: &oxc_ast::ast::CallExpression<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
    out: &mut Vec<TypeScriptAssertion>,
) {
    let Some(done) = context.receiver else {
        return;
    };
    // `done` is named only inside one callback: not beside it in the test
    // body (a second settle path), not in a sibling callback or branch.
    if !context.receiver_named_once {
        return;
    }
    for argument in &call.arguments {
        if callback_is_async_or_generator(argument) {
            continue;
        }
        let Some(statements) = function_body_statements_from_argument(argument) else {
            continue;
        };
        if super::tests_extract::argument_parameter_names(argument)
            .iter()
            .any(|parameter| parameter == done)
        {
            continue;
        }
        let mut declared = Vec::new();
        super::tests_extract::collect_block_declared_names(statements, &mut declared);
        if declared.iter().any(|name| name == done) {
            continue;
        }
        let mut settles_at = None;
        for (index, statement) in statements.iter().enumerate() {
            match statement {
                Statement::ExpressionStatement(expression)
                    if is_bare_call_of(&expression.expression, done) =>
                {
                    settles_at = Some(index);
                    break;
                }
                Statement::ExpressionStatement(_) | Statement::VariableDeclaration(_) => {}
                _ => break,
            }
        }
        let Some(settles_at) = settles_at else {
            continue;
        };
        for statement in statements.iter().take(settles_at) {
            collect_expect_assertions_in_statement(statement, source, &context.nested(), out);
        }
    }
}

/// The source text spanning `statements`.
fn statements_text<'s>(statements: &[Statement<'_>], source: &'s SourceText<'_>) -> &'s str {
    let text: &str = source;
    let (Some(first), Some(last)) = (statements.first(), statements.last()) else {
        return "";
    };
    text.get(first.span().start as usize..last.span().end as usize)
        .unwrap_or("")
}

/// Whole-word occurrences of `name` in `text`, counting any in strings and
/// comments too (over-counting only refuses credit).
fn identifier_occurrences(text: &str, name: &str) -> usize {
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
    text.match_indices(name)
        .filter(|(at, _)| {
            !text[..*at].chars().next_back().is_some_and(is_word)
                && !text[at + name.len()..].chars().next().is_some_and(is_word)
        })
        .count()
}

/// Mentions of `name` written as `name.method(`, the only way an AVA matcher
/// is called.
fn receiver_method_call_occurrences(text: &str, name: &str) -> usize {
    let is_word = |c: char| crate::analysis::is_name_letter(c) || c == '_' || c == '$';
    text.match_indices(name)
        .filter(|(at, _)| {
            let before = text[..*at].chars().next_back();
            let rest = &text[at + name.len()..];
            if before.is_some_and(is_word) || rest.chars().next().is_some_and(is_word) {
                return false;
            }
            let Some(after_dot) = rest.strip_prefix('.') else {
                return false;
            };
            let method_len = after_dot
                .find(|c: char| !is_word(c))
                .unwrap_or(after_dot.len());
            method_len > 0 && after_dot[method_len..].starts_with('(')
        })
        .count()
}

/// `name()`: a call of the bare identifier with no arguments.
fn is_bare_call_of(expression: &Expression<'_>, name: &str) -> bool {
    let Expression::CallExpression(call) = expression.get_inner_expression() else {
        return false;
    };
    call.arguments.is_empty()
        && !call.optional
        && matches!(
            call.callee.get_inner_expression(),
            Expression::Identifier(identifier) if identifier.name == name
        )
}

/// `true` for an `async` or generator arrow or function callback.
fn callback_is_async_or_generator(callback: &oxc_ast::ast::Argument<'_>) -> bool {
    match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => arrow.r#async,
        oxc_ast::ast::Argument::FunctionExpression(function) => {
            function.r#async || function.generator
        }
        _ => true,
    }
}

/// `true` for an expression-bodied arrow callback (`() => expect(p)...`).
fn callback_is_expression_arrow(callback: &oxc_ast::ast::Argument<'_>) -> bool {
    match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => arrow.expression,
        _ => false,
    }
}

/// `true` for a generator (or async generator) function callback.
pub(super) fn callback_is_generator(callback: &oxc_ast::ast::Argument<'_>) -> bool {
    matches!(
        callback,
        oxc_ast::ast::Argument::FunctionExpression(function) if function.generator
    )
}

/// The name a function-expression callback binds inside its own body.
fn callback_function_expression_name<'a>(
    callback: &'a oxc_ast::ast::Argument<'a>,
) -> Option<&'a str> {
    match callback {
        oxc_ast::ast::Argument::FunctionExpression(function) => {
            function.id.as_ref().map(|id| id.name.as_str())
        }
        _ => None,
    }
}

/// The source text of an arrow or function callback's body.
fn callback_body_text<'s>(callback: &oxc_ast::ast::Argument<'_>, text: &'s str) -> Option<&'s str> {
    let span = match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => arrow.body.span,
        oxc_ast::ast::Argument::FunctionExpression(function) => function.body.as_ref()?.span,
        _ => return None,
    };
    text.get(span.start as usize..span.end as usize)
}

/// The identifiers a `.then` receiver reads, so a body that re-declares one
/// of them at a substitution or direct-reference site refuses the substitution.
fn receiver_identifiers(receiver: &str) -> impl Iterator<Item = &str> {
    receiver
        .split(|c: char| !(crate::analysis::is_name_letter(c) || c == '_' || c == '$'))
        .filter(|word| word.chars().next().is_some_and(|c| !c.is_ascii_digit()))
}

/// A subtest name (a string or template literal) or an options object
/// without `skip` or `todo`.
fn subtest_leading_argument_runs(argument: &oxc_ast::ast::Argument<'_>, first: bool) -> bool {
    match argument {
        oxc_ast::ast::Argument::StringLiteral(_) | oxc_ast::ast::Argument::TemplateLiteral(_) => {
            first
        }
        oxc_ast::ast::Argument::ObjectExpression(object) if !first => {
            object.properties.iter().all(|property| match property {
                oxc_ast::ast::ObjectPropertyKind::ObjectProperty(property) => !matches!(
                    property.key.static_name().as_deref(),
                    Some("skip" | "todo") | None
                ),
                oxc_ast::ast::ObjectPropertyKind::SpreadProperty(_) => false,
            })
        }
        _ => false,
    }
}

/// The number of parameters of an arrow or function callback.
fn callback_parameter_count(callback: &oxc_ast::ast::Argument<'_>) -> Option<usize> {
    match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => {
            Some(arrow.params.items.len() + usize::from(arrow.params.rest.is_some()))
        }
        oxc_ast::ast::Argument::FunctionExpression(function) => {
            Some(function.params.items.len() + usize::from(function.params.rest.is_some()))
        }
        _ => None,
    }
}

/// AVA `ExecutionContext` methods that return an assertion result, a promise
/// of one, or nothing: none hands back the context.
const AVA_EXECUTION_CONTEXT_METHODS: [&str; 23] = [
    "assert",
    "deepEqual",
    "fail",
    "false",
    "falsy",
    "is",
    "like",
    "log",
    "not",
    "notDeepEqual",
    "notRegex",
    "notThrows",
    "notThrowsAsync",
    "pass",
    "plan",
    "regex",
    "snapshot",
    "teardown",
    "throws",
    "throwsAsync",
    "timeout",
    "true",
    "truthy",
];

/// A strong `t.like` pin requires AVA's own execution context. The implicit
/// `arguments[0]` of a regular callback also exposes it, and a parameter
/// initializer can replace the method before the callback body starts.
fn plain_ava_like_receiver(callback: &oxc_ast::ast::Argument<'_>) -> Option<String> {
    use oxc_ast_visit::{Visit, walk};

    struct ReceiverUses<'a> {
        name: &'a str,
        reads: usize,
        method_calls: usize,
        opaque: bool,
    }
    impl<'a> Visit<'a> for ReceiverUses<'_> {
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            self.reads += usize::from(id.name == self.name);
            self.opaque |= matches!(id.name.as_str(), "arguments" | "eval");
        }
        fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.opaque |= id.name == self.name;
        }
        fn visit_with_statement(&mut self, _: &oxc_ast::ast::WithStatement<'a>) {
            self.opaque = true;
        }
        fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
            if let Expression::StaticMemberExpression(member) = call.callee.get_inner_expression()
                && matches!(member.object.get_inner_expression(), Expression::Identifier(id) if id.name == self.name)
            {
                self.method_calls += 1;
                // `t.valueOf()` (inherited from `Object.prototype`) or any
                // method this list does not know may return the context
                // itself, whose `like` the test can then replace (#18626
                // review). Only AVA's own assertions and test utilities keep
                // `t` a plain receiver.
                self.opaque |=
                    !AVA_EXECUTION_CONTEXT_METHODS.contains(&member.property.name.as_str());
            }
            walk::walk_call_expression(self, call);
        }
    }
    if callback_parameter_count(callback) != Some(1) {
        return None;
    }
    let name = first_plain_parameter(callback)?;
    let body = super::tests_extract::function_body_statements_from_argument(callback)?;
    let mut uses = ReceiverUses {
        name,
        reads: 0,
        method_calls: 0,
        opaque: false,
    };
    for statement in body {
        uses.visit_statement(statement);
    }
    (!uses.opaque && uses.reads == uses.method_calls).then(|| name.to_owned())
}

/// The callback's first parameter when it is a plain identifier.
fn first_plain_parameter<'a>(callback: &'a oxc_ast::ast::Argument<'a>) -> Option<&'a str> {
    let params = match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => &arrow.params,
        oxc_ast::ast::Argument::FunctionExpression(function) => &function.params,
        _ => return None,
    };
    match &params.items.first()?.pattern {
        oxc_ast::ast::BindingPattern::BindingIdentifier(ident) => Some(ident.name.as_str()),
        _ => None,
    }
}

pub(crate) fn collect_expect_assertions_from_statement_vec(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
    out: &mut Vec<TypeScriptAssertion>,
) {
    for stmt in statements {
        collect_expect_assertions_in_statement(stmt, source, context, out);
        if statement_completes_abruptly(stmt)
            || super::environment_gate::exits_on_environment(stmt, source.text())
        {
            break;
        }
    }
}

/// Match the simplest `expect(actual).matcher(...)` shape on a top-level
/// expression. Async-aware `.resolves.matcher` / `.rejects.matcher`
/// chains are recognised by checking for one extra member-access hop
/// before the inner `expect(...)` call; the matcher remains the final
/// property name.
pub(crate) fn expect_assertion_from_expression(
    expr: &Expression<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
) -> Option<TypeScriptAssertion> {
    let bindings = context.bindings;
    let expr = match expr {
        Expression::AwaitExpression(await_expr) => &await_expr.argument,
        _ => expr,
    };
    let Expression::CallExpression(outer_call) = expr else {
        return None;
    };
    let Expression::StaticMemberExpression(outer_member) = &outer_call.callee else {
        return None;
    };
    let matcher = outer_member.property.name.as_str();

    // Inner shape is `expect(...)` plus up to two chain hops between the
    // `expect(...)` call and the matcher: a `.resolves` / `.rejects` async
    // modifier and/or a `.not` negation, in either order
    // (`expect(x).not.toBe(y)`, `expect(x).rejects.not.toBe(y)`;
    // RIPR-SPEC-0243 rule 2).
    let inner = &outer_member.object;
    let ordinary = bindings
        .runner_expect_reachable()
        .then(|| expect_assertion_chain(inner))
        .flatten();
    let (expect_call, async_modifier, negated) = ordinary.or_else(|| {
        let context = bindings.vitest_for_context.as_deref()?;
        let expect = super::vitest_context::expect_call(expr, context)?;
        Some((expect, None, false))
    })?;

    // RIPR-SPEC-0243 rule 2 (#8712): under `.not` the matcher operand is not
    // an expected value, so neither a mock-call payload nor an exact error
    // payload is read.
    let mock_payload = if negated {
        None
    } else {
        mock_payload_from_assertion(matcher, expect_call, outer_call, source)
    };
    let error_payload = if negated {
        None
    } else {
        error_payload_from_assertion(matcher, async_modifier, outer_call, source)
    };
    // RIPR-SPEC-0262: the file's own matcher passes only on `===`. The same
    // credit carries reference identity for RIPR-SPEC-0246 rule 1; `toEqual`
    // is also `exact_value` and must not inherit that property. A negated
    // matcher earns capped weak credit and asserts NON-identity, so it pins
    // neither: the flag stays false for `expect(x).not.toBe(y)` (#8712).
    let credited_strict_custom = !negated
        && async_modifier != Some("rejects")
        && bindings.strict_matchers.iter().any(|name| name == matcher)
        && outer_call.arguments.len() == 1
        && outer_call
            .arguments
            .first()
            .is_some_and(|argument| argument.as_expression().is_some());
    // Both throw-snapshot matchers fail before comparing or recording a
    // snapshot if the callback returns normally. Only read that throw
    // requirement, never the snapshot contents or an exact error payload.
    let throw_snapshot = !negated
        && !bindings.registers_matchers
        && async_modifier.is_none()
        && expect_call.arguments.len() == 1
        && bindings.runner_expects.iter().any(|name| name == "expect")
        && match matcher {
            "toThrowErrorMatchingSnapshot" => outer_call.arguments.is_empty(),
            "toThrowErrorMatchingInlineSnapshot" => has_literal_snapshot_text(outer_call),
            _ => false,
        };
    let (mut oracle_kind, mut oracle_strength) = if throw_snapshot {
        (OracleKind::BroadError, OracleStrength::Weak)
    } else if error_payload.is_some() {
        (OracleKind::ExactErrorVariant, OracleStrength::Strong)
    } else if matcher == "toMatchObject" && async_modifier == Some("rejects") {
        // An error object this extraction could not read stays unresolved
        // (RIPR-SPEC-0250 reads only the returned object).
        (OracleKind::Unknown, OracleStrength::Unknown)
    } else if matcher == "toMatchObject"
        && !negated
        && async_modifier.is_none()
        && bindings.vitest_string_equality()
        && matches!(expect_call.arguments.as_slice(), [actual] if actual.as_expression().is_some())
        && matches!(outer_call.arguments.as_slice(), [expected] if expected.as_expression().is_some_and(string_or_string_array))
    {
        // RIPR-SPEC-0250 rule 4: Vitest compares strings by value and
        // arrays by length and position. No element admits an object subset.
        (OracleKind::ExactValue, OracleStrength::Strong)
    } else if !negated
        && matcher == "toMatchObject"
        && outer_call
            .arguments
            .first()
            .is_some_and(is_scalar_literal_argument)
    {
        // RIPR-SPEC-0250 rule 4: a scalar literal is not an object subset.
        // Outside the confirmed Vitest case, keep the runner-dependent
        // meaning unresolved (#11256).
        (OracleKind::Unknown, OracleStrength::Unknown)
    } else if inline_snapshot_is_literal(matcher, outer_call) {
        // RIPR-SPEC-0247 rule 3: the expected text is written in the test.
        (OracleKind::Snapshot, OracleStrength::Strong)
    } else if credited_strict_custom {
        (OracleKind::ExactValue, OracleStrength::Strong)
    } else {
        oracle_for_matcher(matcher)
    };
    let compares_reference_identity = !negated
        && (TypeScriptAssertion::jest_expect_compares_reference_identity(matcher)
            || credited_strict_custom);

    // Oracle metadata (RIPR-SPEC-0085 §PR5).
    // Extract observed_expression from the first argument of `expect(...)`.
    let observed_expression = expect_call
        .arguments
        .first()
        .and_then(|arg| source_text_for_argument(arg, source));

    // Extract expected_value_or_variant from the first matcher argument when it
    // is a concrete resolvable literal. Detect dynamic args to emit the
    // typescript_dynamic_assertion_unresolved limitation. RIPR-SPEC-0243 rule 2
    // (#8712): a negated matcher operand is not an expected value, so a negated
    // assertion carries no expected value and no expected-value evidence line.
    let (expected_value_or_variant, has_dynamic_matcher_arg) = if negated {
        (None, false)
    } else if throw_snapshot {
        // Only the verified inline form carries literal snapshot text.
        let text = outer_call
            .arguments
            .first()
            .and_then(|arg| source_text_for_argument(arg, source));
        (text, false)
    } else {
        match instance_class_argument(matcher, async_modifier, outer_call) {
            Some(class) => (Some(class), false),
            None => extract_matcher_expected_value(matcher, &error_payload, outer_call, source),
        }
    };

    // RIPR-SPEC-0243 rule 9 (#8713): a self-comparing exact matcher with a
    // dynamic expected — `expect(price(150)).toBe(price(150))`, or the
    // one-hop-local spelling `const a = price(150); expect(a).toBe(a)` — is a
    // tautology. Both sides run the changed code with the same inputs, so the
    // assertion passes under both sides of the diff and can never discriminate
    // a pure change. Read `relational_check` / weak instead of `exact_value` /
    // strong. Literal-vs-literal spellings stay strong here: the value-family
    // observation guard and the predicate self-comparing guard already refuse
    // them credit at the classifier.
    if !negated
        && has_dynamic_matcher_arg
        && matches!(matcher, "toBe" | "toEqual" | "toStrictEqual")
        && self_comparing_matcher_argument(outer_call, source, observed_expression.as_deref())
    {
        oracle_kind = OracleKind::RelationalCheck;
        oracle_strength = OracleStrength::Weak;
    }

    // A top-level asymmetric matcher (`expect.any(String)`, `expect.anything()`,
    // `expect.stringMatching(..)`, `expect.not.*`, `expect.objectContaining(..)`)
    // matches a family of values, not the one the changed behavior produces, so
    // the equality matcher that carries it is a partial check, not `exact_value`.
    if !negated
        && matches!(matcher, "toBe" | "toEqual" | "toStrictEqual")
        && outer_call
            .arguments
            .first()
            .is_some_and(is_top_level_asymmetric_matcher_argument)
    {
        oracle_kind = OracleKind::RelationalCheck;
        oracle_strength = OracleStrength::Weak;
    }
    // #17983: an expected object or array literal that holds an asymmetric
    // matcher or a spread of the observed value below its top level pins only
    // the keys it writes as scalar literals; the match-object rule reads them.
    let mut expected_object_const = None;
    if !negated
        && matches!(matcher, "toEqual" | "toStrictEqual")
        && outer_call.arguments.len() == 1
        && let Some(partial) = outer_call
            .arguments
            .first()
            .and_then(|arg| partial_equal_expected(arg, source, observed_expression.as_deref()))
    {
        oracle_kind = OracleKind::RelationalCheck;
        oracle_strength = OracleStrength::Weak;
        expected_object_const = partial.pinned_object;
    }
    // An equality on a derived property of the changed value (`typeof f(x)`,
    // `[f(x)].length`) observes the value's kind or a constant container size,
    // which the changed behavior need not move; it is not an exact value check.
    if !negated
        && (matches!(matcher, "toBe" | "toEqual" | "toStrictEqual")
            || (matcher == "toMatchObject" && oracle_kind == OracleKind::ExactValue))
        && expect_call
            .arguments
            .first()
            .is_some_and(is_derived_property_observation)
    {
        oracle_kind = OracleKind::RelationalCheck;
        oracle_strength = OracleStrength::Weak;
    }

    // RIPR-SPEC-0243 rule 2 (#8712): a negated matcher earns capped credit —
    // exact and relational matchers read `relational_check` / weak, the smoke
    // list stays smoke, `toThrow*` reads `broad_error` / weak with no exact
    // payload override, the mock list reads `mock_expectation` / weak, and
    // anything else (including snapshots) reads `unknown` / unknown. The cap
    // never raises a grade: chai `.not` and AVA `t.not` already read weak, and
    // this brings the Jest/Vitest spelling to the same capped credit.
    if negated {
        (oracle_kind, oracle_strength) = negated_oracle_cap(matcher);
    }

    // A rejection equality observes the rejected reason, not the fulfilled
    // value. Admit this new credit only for a concrete literal through a
    // known, unshadowed runner binding; the existing binding filter supplies
    // the scope proof. Implicit globals and dynamic arguments keep their
    // current classification (#7315).
    let rendered_call = if async_modifier == Some("rejects")
        && oracle_kind == OracleKind::ExactValue
        && outer_call.arguments.len() == 1
        && expected_value_or_variant.is_some()
        // A literal array is an equality expectation on the rejected reason
        // that the rejection-literal credit does not model; keep it exact_value.
        && outer_call
            .arguments
            .first()
            .is_some_and(|argument| {
            !is_literal_container_argument(argument) || is_literal_argument(argument)
        })
        && bindings.runner_expects.iter().any(|name| name == "expect")
    {
        oracle_kind = OracleKind::ExactErrorVariant;
        Some(format!("expect(...).rejects.{matcher}(...)"))
    } else if async_modifier == Some("rejects")
        && !negated
        && matches!(matcher, "toThrow" | "toThrowError")
        && outer_call.arguments.is_empty()
    {
        // A bare rejection matcher otherwise renders exactly like the
        // synchronous throw form, and the packet projection cannot tell that
        // the test waits for a promise (#20219).
        Some(format!("await expect(...).rejects.{matcher}()"))
    } else if negated && async_modifier.is_none() && matches!(matcher, "toBeTruthy" | "toBeFalsy") {
        // `not` turns the answer around, and on a `boolean` function the
        // answer is the whole value (`asked_answer`, #21991).
        Some(format!("expect(...).not.{matcher}()"))
    } else {
        None
    };

    // Jasmine-only built-in names (`toBeTrue`, `toBeFalse`, `toHaveSize`) are
    // also common names for home-grown matchers. Credit them only in their
    // documented built-in shape: no matcher registration in the file, no
    // `.rejects` (Jasmine has none; the reason is not the returned value),
    // and no argument to the boolean pair. Anything else stays `unknown`.
    let refused_builtin_name = matches!(matcher, "toBeTrue" | "toBeFalse" | "toHaveSize")
        && (bindings.registers_matchers
            || async_modifier == Some("rejects")
            || (matcher != "toHaveSize" && !outer_call.arguments.is_empty()));
    if refused_builtin_name {
        oracle_kind = OracleKind::Unknown;
        oracle_strength = OracleStrength::Unknown;
    }
    // The rejection-literal rendering above describes a credit this refusal
    // withdrew; drop it so the evidence text does not name it.
    let rendered_call = rendered_call.filter(|_| !refused_builtin_name);

    // Jasmine `toBeTrue()` / `toBeFalse()` carry their expected boolean in the
    // matcher name, so they read the same expected value as `toBe(true)` /
    // `toBe(false)`. A negated assertion carries no expected value (#8712).
    let expected_value_or_variant =
        match (negated, matcher, outer_call.arguments.len(), &oracle_kind) {
            (false, "toBeTrue", 0, OracleKind::ExactValue) => Some("true".to_string()),
            (false, "toBeFalse", 0, OracleKind::ExactValue) => Some("false".to_string()),
            _ => expected_value_or_variant,
        };

    // `toBeNull()` and `toBeUndefined()` name the one value they accept. Under
    // `.rejects` that value is the reason, not the result.
    let single_value = single_value_matcher(matcher, observed_expression.as_deref()).filter(|_| {
        !negated
            && async_modifier != Some("rejects")
            && !bindings.registers_matchers
            && outer_call.arguments.is_empty()
            && matches!(oracle_kind, OracleKind::SmokeOnly)
            && !has_spread_argument(expect_call)
            && !expect_call
                .arguments
                .first()
                .is_some_and(is_derived_property_observation)
    });
    let expected_value_or_variant = match single_value {
        Some(expected) => {
            oracle_kind = OracleKind::ExactValue;
            oracle_strength = OracleStrength::Strong;
            Some(expected.to_string())
        }
        None => expected_value_or_variant,
    };

    // RIPR-SPEC-0243 rule 9b (#18871): a boolean projection compared with
    // `true` / `false` is not an exact check on the changed value.
    (oracle_kind, oracle_strength) = demote_boolean_projection(
        (oracle_kind, oracle_strength),
        expect_call
            .arguments
            .first()
            .and_then(Argument::as_expression),
        outer_call
            .arguments
            .first()
            .and_then(Argument::as_expression),
        context.projection_scope,
        matcher,
        async_modifier == Some("resolves"),
        source,
    );
    let oracle_confidence = derive_oracle_confidence(
        &oracle_strength,
        &expected_value_or_variant,
        error_payload.as_ref(),
    );

    Some(TypeScriptAssertion {
        matcher: matcher.to_string(),
        argument_count: outer_call.arguments.len(),
        line: source.line_for_offset(outer_call.span.start as usize),
        oracle_kind,
        oracle_strength,
        mock_payload,
        error_payload,
        observed_start: expect_call.arguments.first().map(|arg| arg.span().start),
        observed_file_len: None,
        observed_expression,
        expected_value_or_variant,
        has_dynamic_matcher_arg,
        dynamic_expected_text: dynamic_argument_text(
            outer_call
                .arguments
                .first()
                .filter(|_| has_dynamic_matcher_arg),
            source,
        ),
        oracle_confidence,
        rendered_call,
        loose_number_expected: false,
        loose_literal_pin: false,
        settles_subject: async_modifier.is_some(),
        compares_reference_identity,
        expected_object_const,
    })
}

/// `t.throws` takes a plain function and `t.throwsAsync` an async one (or a
/// promise, which this reading leaves broad): any other first argument may not
/// throw the error the expectation describes.
pub(super) fn inline_thrower_matches(thrower: &Argument<'_>, asynchronous: bool) -> bool {
    match thrower {
        Argument::ArrowFunctionExpression(arrow) => arrow.r#async == asynchronous,
        Argument::FunctionExpression(function) => {
            function.r#async == asynchronous && !function.generator
        }
        _ => false,
    }
}

/// `check(...values)`: the first argument is not one expression.
fn has_spread_argument(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    call.arguments
        .iter()
        .any(|argument| matches!(argument, Argument::SpreadElement(_)))
}

/// Match an AVA / `node:test`-style assertion `<receiver>.method(actual, expected?)`
/// where `receiver` is the test callback's first parameter (the `t` in
/// `test('name', t => { t.is(...) })`). Requiring the exact receiver identifier
/// keeps this fail-closed: an unrelated `map.is(other)` or `validator.is(v, ty)`
/// is NOT matched, and an unrecognized method returns `None`.
pub(crate) fn ava_assertion_from_expression(
    expr: &Expression<'_>,
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
    receiver: &str,
    ava_runner: bool,
    returned_to_runner: bool,
    projection_scope: &[Statement<'_>],
) -> Option<TypeScriptAssertion> {
    let awaited = matches!(expr, Expression::AwaitExpression(_));
    let expr = match expr {
        Expression::AwaitExpression(await_expr) => &await_expr.argument,
        _ => expr,
    };
    let Expression::CallExpression(call) = expr else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    let Expression::Identifier(object) = &member.object else {
        return None;
    };
    if object.name.as_str() != receiver {
        return None;
    }
    let method = member.property.name.as_str();
    let (oracle_kind, oracle_strength) = if bindings.tap_runner && method == "same" {
        // node-tap compares recursively with coercion, including 1 and "1".
        (OracleKind::RelationalCheck, OracleStrength::Weak)
    } else {
        oracle_for_ava_assertion(method)
    };
    if matches!(oracle_kind, OracleKind::Unknown) {
        // Fail closed: only an explicitly recognized AVA assertion counts.
        return None;
    }
    if assertion_options::switch_off(method, &call.arguments) {
        return None;
    }
    // `t.snapshot` is AVA's own: tape and uvu contexts have no such method,
    // and `node:test` spells it `t.assert.snapshot`.
    let is_snapshot = method == "snapshot";
    if is_snapshot && (!ava_runner || call.arguments.is_empty()) {
        return None;
    }

    // AVA arg order is (actual, expected[, message]). Observed = actual (arg 0);
    // expected value = arg 1 when it is a concrete literal.
    let observed_expression = call
        .arguments
        .first()
        .and_then(|arg| source_text_for_argument(arg, source));
    // `t.snapshot(value, message)`: the second argument is a label, not an
    // expected value.
    let expected_arg = call.arguments.get(1).filter(|_| !is_snapshot);
    // An all-literal array is a literal expectation only for `deepEqual`:
    // `is` / `strictEqual` / `equal` compare by reference or loosely, so a
    // fresh array literal is never the value a call returns and stays a
    // dynamic argument there.
    // `t.like` reads its selector as a literal expectation only for a test
    // registered through AVA's own `test` whose `t` is used solely as
    // `t.method(...)` (`ava_runner` carries both facts at the call site). A
    // `t.like` from tap, or on a `t` that is rebound or passed on, may be a
    // loose `match` or another assertion, so it keeps no pin (#17692).
    let ava_like_receiver = bindings.ava_like_receiver.as_deref() == Some(receiver);
    let like_unverified = method == "like" && !(ava_runner && ava_like_receiver);
    let expected_is_literal = !like_unverified
        && expected_arg.is_some_and(|arg| {
            is_literal_argument(arg) || (method == "deepEqual" && is_literal_array_argument(arg))
        });
    let expected_value_or_variant = if expected_is_literal {
        expected_arg.and_then(|arg| source_text_for_argument(arg, source))
    } else {
        None
    };
    let has_dynamic_matcher_arg = expected_arg.is_some() && !expected_is_literal;

    // RIPR-SPEC-0243 rule 10 (AVA): `t.throws` / `t.throwsAsync` whose
    // expectation object holds a string-literal `message` (optionally with an
    // `instanceOf` class, #17576) compares the message by equality, as
    // `node:assert` does. Other expectation fields (`is`, `name`, `code`,
    // `any`) keep the broad reading, and so do `notThrows*`.
    // Only a test registered through AVA's own `test` import: tape and uvu
    // give `t.throws` a different expectation contract.
    let error_payload = match method {
        // A bare `t.throwsAsync(...)` can outlive the test, so its credit needs
        // an `await` or a `return` the runner waits on.
        "throws" | "throwsAsync"
            if ava_runner && (method == "throws" || awaited || returned_to_runner) =>
        {
            call.arguments
                .get(1)
                .zip(call.arguments.first())
                .filter(|(_, thrower)| inline_thrower_matches(thrower, method == "throwsAsync"))
                .and_then(|(arg, _)| {
                    // The guard reads the payload as text, so hand it the
                    // admitted literal spans alone: a comment inside the
                    // object (`{ /* message: "blank" */ message: "x" }`)
                    // must not supply the value.
                    let expected = throws_payload::ava_message_expectation_text(arg, source)?;
                    Some(TypeScriptErrorPayload {
                        expected,
                        kind: if method == "throwsAsync" {
                            TypeScriptErrorPayloadKind::AvaThrowsAsyncObject
                        } else {
                            TypeScriptErrorPayloadKind::AvaThrowsObject
                        },
                    })
                })
        }
        _ => None,
    };
    let (oracle_kind, oracle_strength) = if error_payload.is_some() {
        (OracleKind::ExactErrorVariant, OracleStrength::Strong)
    } else {
        (oracle_kind, oracle_strength)
    };

    // AVA's own `t.true` / `t.false` name the one value they accept. A second
    // argument is the failure message.
    let single_value = single_value_matcher(method, observed_expression.as_deref())
        .filter(|_| ava_runner && !has_spread_argument(call));
    let (oracle_kind, oracle_strength, expected_value_or_variant, has_dynamic_matcher_arg) =
        match single_value {
            Some(expected) => (
                OracleKind::ExactValue,
                OracleStrength::Strong,
                Some(expected.to_string()),
                false,
            ),
            None => (
                oracle_kind,
                oracle_strength,
                expected_value_or_variant,
                has_dynamic_matcher_arg,
            ),
        };

    // RIPR-SPEC-0243 rule 9b (#18871).
    let (oracle_kind, oracle_strength) = demote_boolean_projection(
        (oracle_kind, oracle_strength),
        call.arguments.first().and_then(Argument::as_expression),
        call.arguments.get(1).and_then(Argument::as_expression),
        projection_scope,
        method,
        false,
        source,
    );
    let oracle_confidence = derive_oracle_confidence(
        &oracle_strength,
        &expected_value_or_variant,
        error_payload.as_ref(),
    );

    Some(TypeScriptAssertion {
        matcher: method.to_string(),
        argument_count: call.arguments.len(),
        line: source.line_for_offset(call.span.start as usize),
        oracle_kind,
        oracle_strength,
        mock_payload: None,
        error_payload,
        observed_start: call.arguments.first().map(|arg| arg.span().start),
        observed_file_len: None,
        observed_expression,
        expected_value_or_variant,
        has_dynamic_matcher_arg,
        dynamic_expected_text: dynamic_argument_text(
            expected_arg.filter(|_| has_dynamic_matcher_arg),
            source,
        ),
        oracle_confidence,
        rendered_call: Some(format!("{receiver}.{method}(...)")),
        loose_number_expected: false,
        loose_literal_pin: false,
        expected_object_const: None,
        settles_subject: false,
        compares_reference_identity: TypeScriptAssertion::ava_compares_reference_identity(method),
    })
}

/// `node:assert` module specifiers whose exports are assertion functions.
const NODE_ASSERT_MODULES: [&str; 4] = [
    "assert",
    "node:assert",
    "assert/strict",
    "node:assert/strict",
];

/// Whether `module` is Deno's standard assertion module: `@std/assert` (an
/// import-map name), `jsr:@std/assert[@range][/subpath]`, or a
/// `https://deno.land/std[@version]/assert/...` or `/testing/asserts.ts` URL.
fn is_deno_std_assert_module(module: &str) -> bool {
    let name = module.strip_prefix("jsr:").unwrap_or(module);
    if let Some(rest) = name.strip_prefix("@std/assert") {
        return rest.is_empty() || rest.starts_with(['@', '/']);
    }
    module
        .strip_prefix("https://deno.land/std")
        .is_some_and(|rest| {
            rest.starts_with(['@', '/'])
                && (rest.contains("/assert/") || rest.ends_with("/testing/asserts.ts"))
        })
}

/// The `node:assert/strict` method a Deno std assertion reads as. Only the
/// truthy, equality and error assertions with an exact node counterpart are
/// mapped; every other export stays unbound (fail-closed). Deno's `assert` is
/// a plain function with no `.equal`-style members, so it binds as the `ok`
/// method rather than as a node assert object.
fn deno_assert_method(export: &str) -> Option<&'static str> {
    match export {
        "assert" => Some("ok"),
        "assertEquals" => Some("deepStrictEqual"),
        "assertStrictEquals" => Some("strictEqual"),
        "assertThrows" => Some("throws"),
        "assertRejects" => Some("rejects"),
        _ => None,
    }
}

/// The chai module specifier.
const CHAI_MODULE: &str = "chai";

/// Which assertion API a binding reaches; it decides how an equality method
/// is graded (#4638 review).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AssertFlavor {
    /// `node:assert/strict`, `assert/strict`, or the `strict` export: `equal`
    /// / `deepEqual` are the strict (`Object.is` / deep-strict) comparisons.
    NodeStrict,
    /// Legacy `node:assert`: `equal` / `deepEqual` compare with loose `==`.
    NodeLegacy,
    /// chai's TDD `assert`: `equal` is loose `==`, `deepEqual` is strict deep
    /// equality.
    Chai,
    /// `uvu/assert`: `is` uses strict equality, `equal` compares deeply.
    Uvu,
    /// ubq's `assert` (`import { assert } from "ubqtest"`, #21703): `equal` is
    /// `Object.is` and `deepEqual` is strict deep equality.
    Ubq,
}

/// Module-level bindings through which a test file reaches an assertion
/// library that is not a test-callback receiver (#4547): `node:assert` (and
/// its `/strict` variant), chai's `assert` / `expect`, and explicit runner
/// `expect` imports for literal rejection equality (#7315).
///
/// Only names the file IMPORTS from one of those modules are recorded — an
/// ESM import or a top-level `require(...)` binding — so a locally declared
/// `assert` / `strictEqual` helper is never credited as an oracle.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct TypeScriptAssertionBindings {
    /// The authenticated receiver of one synchronous whole-row equality assertion.
    vitest_for_context: Option<String>,
    /// Identifiers bound to an assert object (`assert.strictEqual(...)`),
    /// whether the binding is itself the callable `assert(value)`, and the
    /// API it reaches.
    assert_objects: Vec<(String, bool, AssertFlavor)>,
    /// Identifiers bound to a single assert method (`strictEqual`), with the
    /// method they name and the API it comes from.
    assert_methods: Vec<(String, String, AssertFlavor)>,
    /// Identifiers bound to chai's `expect`.
    chai_expects: Vec<String>,
    /// Identifiers bound to the chai module (`chai.expect`, `chai.assert`).
    chai_modules: Vec<String>,
    /// Explicit Jest/Vitest `expect` imports eligible for literal rejection
    /// equality credit. Ordinary matcher admission remains unchanged.
    runner_expects: Vec<String>,
    /// Identifiers bound to Vitest's `expect`, which is built on chai and
    /// also answers chai's BDD chains (`expect(x).to.equal(y)`).
    vitest_expects: Vec<String>,
    /// What the bare name `expect` reaches (RIPR-SPEC-0243 rule 3).
    expect_binding: ExpectBinding,
    /// Identifiers bound to `node:test`'s default export, `test` or `it`,
    /// whose test context carries `t.assert` (RIPR-SPEC-0252).
    node_test_locals: Vec<String>,
    /// Identifiers bound to Playwright Test's `test`, whose awaited
    /// `test.step(name, body)` runs `body` inside the test (RIPR-SPEC-0243
    /// rule 16).
    playwright_tests: Vec<String>,
    /// Names that reach a `waitFor` that polls until its callback passes
    /// (RIPR-SPEC-0243 rule 31).
    wait_for: super::wait_for::WaitForBindings,
    /// Whether the test being read was registered through one of
    /// `node_test_locals`; set only by `for_registration`, so any other
    /// path reads no context assert.
    node_test_runner: bool,
    /// A Tap registration whose callback passed the context and completion checks.
    tap_runner: bool,
    /// Identifiers bound to AVA's `test` (`import test from "ava"`), whose
    /// `t.throws` expectation object is AVA's (RIPR-SPEC-0243 rule 10).
    ava_tests: Vec<String>,
    /// Whether the test being read was registered through one of
    /// `ava_tests`; set only by `for_registration`.
    ava_runner: bool,
    /// AVA callback parameter whose value only occurs as a method receiver.
    ava_like_receiver: Option<String>,
    /// Custom matchers the file registers with `expect.extend` that pass
    /// only on strict equality (RIPR-SPEC-0262).
    strict_matchers: Vec<String>,
    /// Whether the file may register its own matchers (`expect.extend`,
    /// `addMatchers`), which can redefine a Jasmine-only built-in name.
    registers_matchers: bool,
    /// Received arguments whose function values are inspected, never called.
    /// Shared by every scope. A test may use only its admitted assertions.
    unused_callbacks: Option<std::sync::Arc<std::collections::HashMap<u32, u32>>>,
    /// Namespace binding for audited `fast-check` (`import * as fc` / default).
    pub(crate) fast_check_namespace: Option<String>,
    /// Named `assert` imports from `fast-check`.
    pub(crate) fast_check_assert_locals: Vec<String>,
    /// Named `property` imports from `fast-check`.
    pub(crate) fast_check_property_locals: Vec<String>,
    /// Named `asyncProperty` imports from `fast-check`.
    pub(crate) fast_check_async_property_locals: Vec<String>,
    /// Whether the file is a module or a strict script, so a block-level
    /// function declaration stays inside its block. A sloppy script (`.cjs`)
    /// hoists it to the enclosing function scope (Annex B).
    block_functions_are_lexical: bool,
}

/// What the identifier `expect` names in a test body (RIPR-SPEC-0243 rule 3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ExpectBinding {
    /// Not bound in the file: the runner global.
    #[default]
    Global,
    /// Imported from a test runner, or destructured from the Vitest test
    /// context parameter.
    Runner,
    /// The bare name is a Vitest value import, with no custom equality
    /// testers visible in this file.
    Vitest,
    /// Bound to anything else: a local declaration, another parameter, or an
    /// import from another module (chai's `expect` is read by its own step).
    Other,
}

/// Finds `<local>.extend(...)` on a Vitest `expect` binding.
struct ExtendCalls<'b> {
    locals: &'b [String],
    found: bool,
}

impl<'a> oxc_ast_visit::Visit<'a> for ExtendCalls<'_> {
    fn visit_static_member_expression(
        &mut self,
        member: &oxc_ast::ast::StaticMemberExpression<'a>,
    ) {
        if member.property.name == "extend"
            && matches!(member.object.get_inner_expression(), Expression::Identifier(object)
                if self.locals.iter().any(|local| local == object.name.as_str()))
        {
            self.found = true;
        }
        oxc_ast_visit::walk::walk_static_member_expression(self, member);
    }
}

/// Modules whose `expect` export is the Jest/Vitest-style matcher API.
const RUNNER_EXPECT_MODULES: [&str; 4] =
    ["vitest", "@jest/globals", "@playwright/test", "bun:test"];

impl TypeScriptAssertionBindings {
    /// The file's own names for assertion APIs, beyond the usual ones.
    pub(crate) fn assertion_names(&self) -> Vec<&str> {
        self.assert_objects
            .iter()
            .map(|(name, _, _)| name)
            .chain(self.assert_methods.iter().map(|(name, _, _)| name))
            .chain(&self.chai_expects)
            .chain(&self.chai_modules)
            .chain(&self.runner_expects)
            .chain(&self.vitest_expects)
            .chain(&self.vitest_for_context)
            .chain(&self.ava_like_receiver)
            .chain(&self.fast_check_namespace)
            .chain(&self.fast_check_assert_locals)
            .map(String::as_str)
            .collect()
    }

    /// Collect the assertion-library bindings of a file from its extracted
    /// `imports` plus top-level `require('<module>').<member>` declarations
    /// (`const expect = require('chai').expect`), which the import extractor
    /// does not record.
    pub(crate) fn from_program(
        statements: &oxc_allocator::Vec<'_, Statement<'_>>,
        imports: &[TypeScriptImport],
        source: &str,
    ) -> Self {
        let mut bindings = Self::default();
        for import in imports {
            bindings.bind(
                &import.source,
                import.imported.as_deref(),
                import.namespace,
                &import.local,
            );
            if import.local == "expect" {
                bindings.expect_binding = if !import.namespace
                    && import.imported.as_deref() == Some("expect")
                    && RUNNER_EXPECT_MODULES.contains(&import.source.as_str())
                {
                    ExpectBinding::Runner
                } else {
                    ExpectBinding::Other
                };
            }
        }
        if statements.iter().any(statement_declares_expect) {
            bindings.expect_binding = ExpectBinding::Other;
        }
        for stmt in statements {
            // The relation inventory also records re-exports. Only actual
            // local value imports can establish the new runner credit.
            if let Statement::ImportDeclaration(import) = stmt {
                // Bind an actual ESM value import only. Re-exports and
                // similarly named local helpers supply no uvu assertions.
                if import.source.value == "uvu/assert"
                    && import.import_kind != ImportOrExportKind::Type
                    && let Some(specifiers) = &import.specifiers
                    && super::uvu_suites::run_suites(statements).is_some()
                {
                    for specifier in specifiers {
                        match specifier {
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
                                bindings.assert_objects.push((
                                    ns.local.name.to_string(),
                                    false,
                                    AssertFlavor::Uvu,
                                ));
                            }
                            ImportDeclarationSpecifier::ImportSpecifier(named)
                                if named.import_kind != ImportOrExportKind::Type
                                    && let Some(method) =
                                        super::owners::module_export_name_text(&named.imported)
                                    && assert_method_is_recognized(&method, AssertFlavor::Uvu) =>
                            {
                                bindings.assert_methods.push((
                                    named.local.name.to_string(),
                                    method,
                                    AssertFlavor::Uvu,
                                ));
                            }
                            _ => {}
                        }
                    }
                }
                if import.source.value == "ubqtest"
                    && import.import_kind != ImportOrExportKind::Type
                {
                    for specifier in import.specifiers.iter().flatten() {
                        if let ImportDeclarationSpecifier::ImportSpecifier(named) = specifier
                            && named.import_kind != ImportOrExportKind::Type
                            && super::owners::module_export_name_text(&named.imported).as_deref()
                                == Some("assert")
                        {
                            bindings.assert_objects.push((
                                named.local.name.to_string(),
                                true,
                                AssertFlavor::Ubq,
                            ));
                        }
                    }
                }
                if import.import_kind != ImportOrExportKind::Type
                    && matches!(import.source.value.as_str(), "vitest" | "@jest/globals")
                    && let Some(specifiers) = &import.specifiers
                {
                    for specifier in specifiers {
                        // Vitest re-exports chai's TDD `assert` under its own
                        // name (`import { assert } from "vitest"`, #20504).
                        if let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier
                            && specifier.import_kind != ImportOrExportKind::Type
                            && import.source.value == "vitest"
                            && super::owners::module_export_name_text(&specifier.imported)
                                .as_deref()
                                == Some("assert")
                        {
                            bindings.assert_objects.push((
                                specifier.local.name.to_string(),
                                true,
                                AssertFlavor::Chai,
                            ));
                        }
                        if let ImportDeclarationSpecifier::ImportSpecifier(specifier) = specifier
                            && specifier.import_kind != ImportOrExportKind::Type
                            && super::owners::module_export_name_text(&specifier.imported)
                                .as_deref()
                                == Some("expect")
                        {
                            if import.source.value == "vitest"
                                && specifier.local.name == "expect"
                                && bindings.expect_binding == ExpectBinding::Runner
                                && !source.contains("addEqualityTesters")
                            {
                                bindings.expect_binding = ExpectBinding::Vitest;
                            }
                            bindings
                                .runner_expects
                                .push(specifier.local.name.to_string());
                            if import.source.value.as_str() == "vitest" {
                                bindings
                                    .vitest_expects
                                    .push(specifier.local.name.to_string());
                            }
                        }
                    }
                }
                continue;
            }
            let Statement::VariableDeclaration(decl) = stmt else {
                continue;
            };
            for declarator in &decl.declarations {
                let Some(init) = &declarator.init else {
                    continue;
                };
                let Expression::StaticMemberExpression(member) = init.get_inner_expression() else {
                    continue;
                };
                let Some(module) = require_string_literal_source(&member.object) else {
                    continue;
                };
                let Some(local) = super::owners::binding_identifier_name(&declarator.id) else {
                    continue;
                };
                bindings.bind(&module, Some(member.property.name.as_str()), false, local);
            }
        }
        // `export { test } from "node:test"` reaches here as an import but
        // binds no local, so a `test` in scope is some other binding.
        let reexported = node_test_reexported_names(statements);
        bindings
            .node_test_locals
            .retain(|local| !reexported.iter().any(|name| name == local));
        // `export { waitFor } from "@testing-library/react"` binds none either.
        let reexported = super::wait_for::reexported_names(statements);
        bindings.wait_for = bindings
            .wait_for
            .without_shadowed(|local| reexported.iter().any(|name| name == local));
        // `expect.extend({ equal() { ... } })` can replace a chai terminal
        // on the shared assertion object, so a file that extends its Vitest
        // `expect` keeps only the Jest-matcher reading.
        if !bindings.vitest_expects.is_empty() {
            let mut extends = ExtendCalls {
                locals: &bindings.vitest_expects,
                found: false,
            };
            for stmt in statements {
                oxc_ast_visit::Visit::visit_statement(&mut extends, stmt);
            }
            if extends.found {
                bindings.vitest_expects.clear();
            }
        }
        bindings
    }

    /// Record one `local` name bound to `imported` (`None` for an ESM
    /// namespace import) of `module`.
    fn bind(&mut self, module: &str, imported: Option<&str>, namespace: bool, local: &str) {
        let local = local.to_string();
        // Only a binding of the test function itself can register a test
        // whose callback receives a `TestContext`; `describe as test` hands
        // its callback a `SuiteContext` with no `assert` (RIPR-SPEC-0252).
        if module == "node:test" && matches!(imported, Some("default" | "test" | "it")) {
            self.node_test_locals.push(local.clone());
        }
        if module == "ava" && matches!(imported, Some("default" | "test")) {
            self.ava_tests.push(local.clone());
        }
        if module == "@playwright/test" && imported == Some("test") && !namespace {
            self.playwright_tests.push(local.clone());
        }
        if !namespace {
            self.wait_for.bind(module, imported, &local);
        }
        if NODE_ASSERT_MODULES.contains(&module) {
            let flavor = if module.ends_with("/strict") {
                AssertFlavor::NodeStrict
            } else {
                AssertFlavor::NodeLegacy
            };
            match imported {
                // `import * as assert from 'node:assert'` — an object, not callable.
                None => self.assert_objects.push((local, false, flavor)),
                // Default export / whole-module `require` are the callable
                // `assert` function of the module.
                Some("default") => self.assert_objects.push((local, true, flavor)),
                // The `strict` export is strict mode from either module.
                Some("strict") => {
                    self.assert_objects
                        .push((local, true, AssertFlavor::NodeStrict));
                }
                Some(method) if !namespace && assert_method_is_recognized(method, flavor) => {
                    self.assert_methods
                        .push((local, method.to_string(), flavor));
                }
                Some(_) => {}
            }
        } else if is_deno_std_assert_module(module) {
            // Deno's std assertions read like their `node:assert/strict`
            // counterparts: `assertEquals` is a deep strict equality,
            // `assertStrictEquals` an identity-strict one, `assert` a truthy
            // check and `assertThrows` / `assertRejects` a broad error check.
            // A namespace import and any other export stay unbound.
            match imported {
                Some(name) if !namespace => {
                    if let Some(method) = deno_assert_method(name) {
                        self.assert_methods.push((
                            local,
                            method.to_string(),
                            AssertFlavor::NodeStrict,
                        ));
                    }
                }
                _ => {}
            }
        } else if module == CHAI_MODULE {
            match imported {
                None | Some("default") => self.chai_modules.push(local),
                Some("assert") => self.assert_objects.push((local, true, AssertFlavor::Chai)),
                Some("expect") => self.chai_expects.push(local),
                Some(_) => {}
            }
        } else if module == "fast-check" {
            match imported {
                None if namespace => self.fast_check_namespace = Some(local),
                Some("default") if !namespace => self.fast_check_namespace = Some(local),
                Some("assert") if !namespace => self.fast_check_assert_locals.push(local),
                Some("property") if !namespace => self.fast_check_property_locals.push(local),
                Some("asyncProperty") if !namespace => {
                    self.fast_check_async_property_locals.push(local);
                }
                _ => {}
            }
        }
    }

    /// Tap does not supply Jest's ambient `expect`. Explicit assertion imports
    /// retain their own independently established bindings.
    pub(crate) fn for_tap_registration(mut self) -> Self {
        self.tap_runner = true;
        if self.expect_binding == ExpectBinding::Global {
            self.expect_binding = ExpectBinding::Other;
        }
        self
    }

    /// These bindings minus every local name `is_shadowed` reports as
    /// re-declared closer to the assertion (#4638 review): a test-body
    /// declaration, a test or describe callback parameter, or an enclosing
    /// describe-body declaration. A shadowed name no longer reaches the
    /// imported library, so crediting it would credit a local helper.
    pub(crate) fn without_shadowed(&self, is_shadowed: impl Fn(&str) -> bool) -> Self {
        Self {
            vitest_for_context: self
                .vitest_for_context
                .as_ref()
                .filter(|local| !is_shadowed(local))
                .cloned(),
            assert_objects: self
                .assert_objects
                .iter()
                .filter(|(local, _, _)| !is_shadowed(local))
                .cloned()
                .collect(),
            assert_methods: self
                .assert_methods
                .iter()
                .filter(|(local, _, _)| !is_shadowed(local))
                .cloned()
                .collect(),
            chai_expects: self
                .chai_expects
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            chai_modules: self
                .chai_modules
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            runner_expects: self
                .runner_expects
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            vitest_expects: self
                .vitest_expects
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            expect_binding: if is_shadowed("expect") {
                ExpectBinding::Other
            } else {
                self.expect_binding
            },
            node_test_locals: self
                .node_test_locals
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            playwright_tests: self
                .playwright_tests
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            wait_for: self.wait_for.without_shadowed(&is_shadowed),
            node_test_runner: self.node_test_runner,
            tap_runner: self.tap_runner,
            ava_tests: self
                .ava_tests
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            ava_runner: self.ava_runner,
            ava_like_receiver: self.ava_like_receiver.clone(),
            strict_matchers: self.strict_matchers.clone(),
            registers_matchers: self.registers_matchers,
            unused_callbacks: self.unused_callbacks.clone(),
            fast_check_namespace: self
                .fast_check_namespace
                .as_ref()
                .filter(|local| !is_shadowed(local))
                .cloned(),
            fast_check_assert_locals: self
                .fast_check_assert_locals
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            fast_check_property_locals: self
                .fast_check_property_locals
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            fast_check_async_property_locals: self
                .fast_check_async_property_locals
                .iter()
                .filter(|local| !is_shadowed(local))
                .cloned()
                .collect(),
            block_functions_are_lexical: self.block_functions_are_lexical,
        }
    }

    /// These bindings for a file whose block-function scoping is `lexical`
    /// (a module or strict script) or hoisting (a sloppy script).
    pub(crate) fn with_block_function_scope(mut self, lexical: bool) -> Self {
        self.block_functions_are_lexical = lexical;
        self
    }

    /// These bindings for a test registered through a callee whose root
    /// identifier is `callee_root` (`test`, `it`, `test.only`): the
    /// `node:test` context assert is read only when that root is bound to
    /// `node:test` (RIPR-SPEC-0252), not merely because the file imports it.
    /// Whether the registration root is bound to AVA's `test`, whose macro form
    /// `test(title, macro, fn)` puts the callback at argument 2.
    pub(crate) fn registration_is_ava(&self, callee_root: Option<&str>) -> bool {
        callee_root.is_some_and(|root| self.ava_tests.iter().any(|local| local == root))
    }

    pub(crate) fn for_registration(
        &self,
        callee_root: Option<&str>,
        callback: &oxc_ast::ast::Argument<'_>,
    ) -> Self {
        let mut bindings = self.clone();
        bindings.node_test_runner =
            callee_root.is_some_and(|root| self.node_test_locals.iter().any(|local| local == root));
        bindings.ava_runner =
            callee_root.is_some_and(|root| self.ava_tests.iter().any(|local| local == root));
        if bindings.ava_runner {
            bindings.ava_like_receiver = plain_ava_like_receiver(callback);
        }
        bindings
    }

    /// These bindings with the file's strict custom matchers
    /// (RIPR-SPEC-0262).
    pub(crate) fn with_strict_matchers(mut self, names: Vec<String>) -> Self {
        self.strict_matchers = names;
        self
    }

    /// These bindings with whether the file may register its own matchers
    /// ([`file_may_register_matchers`]).
    pub(crate) fn with_registers_matchers(mut self, registers: bool) -> Self {
        self.registers_matchers = registers;
        self
    }

    /// The named whole-row context that supplies one direct equality assertion.
    pub(super) fn with_vitest_for_context(mut self, context: String) -> Self {
        self.vitest_for_context = Some(context);
        self
    }

    /// These bindings with `expect` destructured from the Vitest test
    /// context parameter (`test("x", ({ expect }) => ...)`).
    pub(crate) fn with_context_expect(mut self) -> Self {
        self.expect_binding = ExpectBinding::Runner;
        self
    }

    /// Whether the file and local scope establish Vitest's built-in equality.
    pub(super) fn vitest_string_equality(&self) -> bool {
        self.expect_binding == ExpectBinding::Vitest && !self.registers_matchers
    }

    /// Whether a bare `expect(...)` call reaches the Jest/Vitest matcher API
    /// (RIPR-SPEC-0243 rule 3).
    pub(crate) fn runner_expect_reachable(&self) -> bool {
        self.expect_binding != ExpectBinding::Other
    }

    /// Whether `name` is the local name of any recorded binding.
    pub(crate) fn binds_local(&self, name: &str) -> bool {
        self.assert_objects
            .iter()
            .any(|(local, _, _)| local == name)
            || self
                .assert_methods
                .iter()
                .any(|(local, _, _)| local == name)
            || self.chai_expects.iter().any(|local| local == name)
            || self.chai_modules.iter().any(|local| local == name)
            || self.runner_expects.iter().any(|local| local == name)
    }

    fn is_empty(&self) -> bool {
        self.assert_objects.is_empty()
            && self.assert_methods.is_empty()
            && self.chai_expects.is_empty()
            && self.chai_modules.is_empty()
    }

    fn assert_object(&self, name: &str) -> Option<(bool, AssertFlavor)> {
        self.assert_objects
            .iter()
            .find(|(local, _, _)| local == name)
            .map(|(_, callable, flavor)| (*callable, *flavor))
    }

    fn assert_method(&self, name: &str) -> Option<(&str, AssertFlavor)> {
        self.assert_methods
            .iter()
            .find(|(local, _, _)| local == name)
            .map(|(_, method, flavor)| (method.as_str(), *flavor))
    }

    /// The rendered receiver text and API when `expression` is an assert
    /// object: `assert` or `chai.assert`.
    fn assert_object_text(&self, expression: &Expression<'_>) -> Option<(String, AssertFlavor)> {
        match expression {
            Expression::Identifier(ident) => self
                .assert_object(ident.name.as_str())
                .map(|(_, flavor)| (ident.name.to_string(), flavor)),
            Expression::StaticMemberExpression(member)
                if member.property.name.as_str() == "assert" =>
            {
                let Expression::Identifier(module) = &member.object else {
                    return None;
                };
                self.chai_modules
                    .iter()
                    .any(|local| local == module.name.as_str())
                    .then(|| (format!("{}.assert", module.name), AssertFlavor::Chai))
            }
            _ => None,
        }
    }

    /// The rendered callee text when `callee` is chai's `expect`: `expect` or
    /// `chai.expect`.
    fn chai_expect_text(&self, callee: &Expression<'_>) -> Option<String> {
        match callee {
            Expression::Identifier(ident) => self
                .chai_expects
                .iter()
                .chain(&self.vitest_expects)
                .any(|local| local == ident.name.as_str())
                .then(|| ident.name.to_string()),
            Expression::StaticMemberExpression(member)
                if member.property.name.as_str() == "expect" =>
            {
                let Expression::Identifier(module) = &member.object else {
                    return None;
                };
                self.chai_modules
                    .iter()
                    .any(|local| local == module.name.as_str())
                    .then(|| format!("{}.expect", module.name))
            }
            _ => None,
        }
    }
}

/// Map a `node:assert` / chai `assert` method to an oracle kind + strength
/// (#4547). Positive strict equality pins the exact value; loose (`==`)
/// equality, negated equality and pattern/containment checks stay
/// relational; truthiness and error assertions stay smoke / broad. Unknown
/// methods — including a method the binding's API does not have — return
/// `Unknown` (fail-closed) and are not credited.
///
/// `equal` / `deepEqual` depend on the API (#4638 review): strict under
/// `node:assert/strict`, loose `==` under legacy `node:assert`; chai's
/// `equal` is loose while its `deepEqual` is strict deep equality.
pub(crate) fn oracle_for_assert_method(
    method: &str,
    flavor: AssertFlavor,
) -> (OracleKind, OracleStrength) {
    let exact = (OracleKind::ExactValue, OracleStrength::Strong);
    let relational = (OracleKind::RelationalCheck, OracleStrength::Weak);
    let smoke = (OracleKind::SmokeOnly, OracleStrength::Smoke);
    let broad_error = (OracleKind::BroadError, OracleStrength::Weak);
    if flavor == AssertFlavor::Uvu {
        return match method {
            "is" | "equal" => exact,
            "ok" | "not" => smoke,
            _ => (OracleKind::Unknown, OracleStrength::Unknown),
        };
    }
    if flavor == AssertFlavor::Ubq {
        return match method {
            "equal" | "deepEqual" => exact,
            "notEqual" | "match" | "matchOnly" | "contains" | "notContains" | "containsMatch"
            | "greaterThan" | "greaterThanOrEqual" | "lessThan" | "lessThanOrEqual" | "close" => {
                relational
            }
            // The callable `assert(value)`; ubq has no `assert.ok`.
            "ok" => smoke,
            "throws" | "rejects" => broad_error,
            _ => (OracleKind::Unknown, OracleStrength::Unknown),
        };
    }
    let chai = flavor == AssertFlavor::Chai;
    match method {
        "strictEqual" | "deepStrictEqual" => exact,
        "equal" if flavor == AssertFlavor::NodeStrict => exact,
        "deepEqual" if flavor != AssertFlavor::NodeLegacy => exact,
        "equal" | "deepEqual" | "notStrictEqual" | "notDeepStrictEqual" | "notEqual"
        | "notDeepEqual" | "match" => relational,
        "doesNotMatch" if !chai => relational,
        "notMatch" | "include" | "notInclude" | "lengthOf" if chai => relational,
        "ok" => smoke,
        "isTrue" | "isFalse" | "isOk" | "isNotOk" | "isNull" | "isUndefined" | "isDefined"
            if chai =>
        {
            smoke
        }
        "throws" | "doesNotThrow" => broad_error,
        "rejects" | "doesNotReject" if !chai => broad_error,
        _ => (OracleKind::Unknown, OracleStrength::Unknown),
    }
}

fn assert_method_is_recognized(method: &str, flavor: AssertFlavor) -> bool {
    !matches!(
        oracle_for_assert_method(method, flavor).0,
        OracleKind::Unknown
    )
}

/// Names a top-level `export { ... } from "node:test"` re-exports. The
/// import extractor records them as imports, but they bind nothing in this
/// file.
fn node_test_reexported_names(statements: &oxc_allocator::Vec<'_, Statement<'_>>) -> Vec<String> {
    let mut names = Vec::new();
    for stmt in statements {
        let Statement::ExportNamedDeclaration(export) = stmt else {
            continue;
        };
        if export.declaration.is_some()
            || export.source.as_ref().map(|source| source.value.as_str()) != Some("node:test")
        {
            continue;
        }
        names.extend(
            export.specifiers.iter().filter_map(|specifier| {
                super::owners::module_export_name_text(&specifier.exported)
            }),
        );
    }
    names
}

/// RIPR-SPEC-0252 rule 1: `t.assert.<method>(...)` on a `node:test` test
/// context. `t.assert` exposes the top-level `node:assert` functions, so the
/// call reads as legacy `node:assert` does (`equal` is loose `==`). Only a
/// test registered through a `node:test` binding has this receiver shape; AVA's
/// `t.assert(value)` is a call, not a member object, and is read elsewhere.
fn node_test_context_assert_assertion(
    expr: &Expression<'_>,
    source: &SourceText<'_>,
    receiver: &str,
    context: &AssertionContext<'_>,
) -> Option<TypeScriptAssertion> {
    if !context.bindings.node_test_runner {
        return None;
    }
    let expr = match expr {
        Expression::AwaitExpression(await_expr) => &await_expr.argument,
        _ => expr,
    };
    let Expression::CallExpression(call) = expr else {
        return None;
    };
    let Expression::StaticMemberExpression(member) = &call.callee else {
        return None;
    };
    // Rule 1, amended: `t["assert"]` with a string-literal key names the
    // same member as `t.assert`.
    let (object, assert_text) = match &member.object {
        Expression::StaticMemberExpression(assert_member)
            if assert_member.property.name.as_str() == "assert" =>
        {
            (&assert_member.object, ".assert")
        }
        Expression::ComputedMemberExpression(assert_member)
            if matches!(
                &assert_member.expression,
                Expression::StringLiteral(key) if key.value.as_str() == "assert"
            ) =>
        {
            (&assert_member.object, "[\"assert\"]")
        }
        _ => return None,
    };
    let Expression::Identifier(object) = object else {
        return None;
    };
    if object.name.as_str() != receiver {
        return None;
    }
    let method = member.property.name.as_str();
    assert_call_assertion(
        call,
        source,
        method,
        AssertFlavor::NodeLegacy,
        format!("{receiver}{assert_text}.{method}"),
        context,
    )
}

/// Match a `node:assert` / chai `assert` call made through an imported
/// binding (#4547): `assert.strictEqual(actual, expected)`,
/// `chai.assert.equal(...)`, a bare named method `strictEqual(actual,
/// expected)`, or the callable `assert(value)` (smoke). The receiver or callee
/// must be a binding [`TypeScriptAssertionBindings`] recorded from an import,
/// so a same-named local helper is not credited. `literal_consts` are the
/// test body's literal `const`s a loose equality may read (RIPR-SPEC-0247
/// rule 2).
pub(crate) fn module_assert_assertion_from_expression(
    expr: &Expression<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
) -> Option<TypeScriptAssertion> {
    let bindings = context.bindings;
    if bindings.is_empty() {
        return None;
    }
    let expr = match expr {
        Expression::AwaitExpression(await_expr) => &await_expr.argument,
        _ => expr,
    };
    let Expression::CallExpression(call) = expr else {
        return None;
    };
    let (method, flavor, callee_text) = match &call.callee {
        Expression::Identifier(ident) => {
            let name = ident.name.as_str();
            match bindings.assert_object(name) {
                Some((true, flavor)) => ("ok", flavor, name.to_string()),
                _ => {
                    let (method, flavor) = bindings.assert_method(name)?;
                    (method, flavor, name.to_string())
                }
            }
        }
        Expression::StaticMemberExpression(member) => {
            let (receiver, flavor) = bindings.assert_object_text(&member.object)?;
            let method = member.property.name.as_str();
            // `ok` stands for the callable form below; `assert.ok(..)` throws
            // in ubq whatever the value is.
            if flavor == AssertFlavor::Ubq && method == "ok" {
                return None;
            }
            (method, flavor, format!("{receiver}.{method}"))
        }
        _ => return None,
    };
    assert_call_assertion(call, source, method, flavor, callee_text, context)
}

/// The assertion an `assert`-style call reads as once its method and API
/// flavor are known: shared by imported `node:assert` / chai bindings and
/// the `node:test` context's `t.assert`.
fn assert_call_assertion(
    call: &oxc_ast::ast::CallExpression<'_>,
    source: &SourceText<'_>,
    method: &str,
    flavor: AssertFlavor,
    callee_text: String,
    context: &AssertionContext<'_>,
) -> Option<TypeScriptAssertion> {
    if flavor == AssertFlavor::Uvu {
        let required = if matches!(method, "is" | "equal") {
            2
        } else {
            1
        };
        if call.optional
            || !(required..=required + 1).contains(&call.arguments.len())
            || call
                .arguments
                .iter()
                .any(|arg| matches!(arg, Argument::SpreadElement(_)))
        {
            return None;
        }
    }
    let (mut oracle_kind, mut oracle_strength) = oracle_for_assert_method(method, flavor);
    if matches!(oracle_kind, OracleKind::Unknown) {
        return None;
    }
    // #17786: `assert(actual === literal)` pins the value as `strictEqual` does.
    if matches!(oracle_kind, OracleKind::SmokeOnly)
        && let Some(assertion) = strict_equality_truthiness_assertion(
            call,
            source,
            method,
            &callee_text,
            context.projection_scope,
        )
    {
        return Some(assertion);
    }
    // RIPR-SPEC-0243 rule 10: `node:assert` `throws` / `rejects` whose
    // second argument is an anchored regex or an all-literal object with a
    // string `message` pins the error. chai's `assert.throws` signature
    // differs and keeps the broad reading.
    let error_payload = match method {
        // ubq tests a regex against the message alone, as `toThrow` does.
        "throws" | "rejects" if flavor == AssertFlavor::Ubq => call
            .arguments
            .get(1)
            .and_then(|arg| ubq_error_payload(method == "rejects", arg, source)),
        "throws" | "rejects" if flavor != AssertFlavor::Chai => call
            .arguments
            .get(1)
            .and_then(|arg| node_assert_error_payload(method == "rejects", arg, source)),
        _ => None,
    };
    if error_payload.is_some() {
        oracle_kind = OracleKind::ExactErrorVariant;
        oracle_strength = OracleStrength::Strong;
    }
    // RIPR-SPEC-0243 rule 10: `assert.match(value, /^literal$/)` with a
    // regex that matches only one string (anchored, no flags but `u`, no
    // metacharacters) is a string equality check, so it pins the value as
    // `strictEqual` does. A wider regex stays a weak relational check.
    // Without `m`, `$` matches only at end of input in JavaScript (ECMAScript
    // Assertion `$`, multiline false), never before a final newline, so
    // `/^literal$/` rejects "literal\n" (checked in node 22).
    let anchored_match_literal = (method == "match" && !matches!(flavor, AssertFlavor::Chai))
        .then(|| call.arguments.get(1))
        .flatten()
        .filter(|arg| matches!(arg, Argument::RegExpLiteral(_)))
        .and_then(|arg| source_text_for_argument(arg, source))
        .and_then(|text| super::error_payload_guard::plain_anchored_regex_text(&text));
    if anchored_match_literal.is_some() {
        oracle_kind = OracleKind::ExactValue;
        oracle_strength = OracleStrength::Strong;
    }
    // RIPR-SPEC-0247 rule 2: loose `==` equality against a literal that
    // coercion cannot reach pins the value as strict equality does.
    // A test-local `const` bound to such a literal reads as the literal.
    let loose_equality = matches!(method, "equal" | "deepEqual")
        && matches!(oracle_kind, OracleKind::RelationalCheck);
    let deep = method == "deepEqual";
    // Set where rule 2 fires; `ts_loose_literal_demotions` reads the pin
    // weak again for a change that may alter the value's type (#17991).
    let mut loose_literal_pin = false;
    let resolved_const = call
        .arguments
        .get(1)
        .filter(|_| loose_equality)
        .and_then(|expected| {
            resolve_loose_literal_const(context.literal_consts, expected, call.span.start)
        });
    if loose_equality
        && (resolved_const.is_some()
            || call
                .arguments
                .get(1)
                .is_some_and(|expected| loose_equality_pins_literal(expected, deep)))
    {
        oracle_kind = OracleKind::ExactValue;
        oracle_strength = OracleStrength::Strong;
        loose_literal_pin = true;
    }
    // Rule 2's typed amendment: `0` and `1` stay weak here, and the
    // classifier credits them against an owner declared to return `number`.
    let loose_number_literal = call
        .arguments
        .get(1)
        .filter(|_| loose_equality && matches!(oracle_kind, OracleKind::RelationalCheck))
        .and_then(|expected| finite_number_literal_text(expected, source));
    let loose_number_expected = loose_number_literal.is_some();
    // Argument order is (actual, expected[, message]). Only equality and
    // relational methods carry an expected argument; a truthiness or error
    // assertion's second argument is a message or error matcher.
    let observed_expression = call
        .arguments
        .first()
        .and_then(|arg| source_text_for_argument(arg, source));
    let takes_expected = matches!(
        oracle_kind,
        OracleKind::ExactValue | OracleKind::RelationalCheck
    );
    let expected_arg = call.arguments.get(1).filter(|_| takes_expected);
    let (expected_value_or_variant, has_dynamic_matcher_arg) = match (
        anchored_match_literal,
        resolved_const.or(loose_number_literal),
    ) {
        (Some(literal), _) => (Some(js_double_quoted(&literal)), false),
        (None, Some(literal)) => (Some(literal.to_string()), false),
        // #17780: an all-literal array or nested literal object is a fixed
        // expected value for a deep comparison, as it is for `toEqual`. A
        // reference comparison (`strictEqual`, loose `equal`) never holds
        // against a fresh literal, so it keeps the dynamic reading.
        (None, None)
            if (matches!(method, "deepEqual" | "deepStrictEqual")
                || (flavor == AssertFlavor::Uvu && method == "equal"))
                && expected_arg.is_some_and(is_literal_container_argument) =>
        {
            (
                expected_arg.and_then(|arg| source_text_for_argument(arg, source)),
                false,
            )
        }
        (None, None) => expected_argument_metadata(expected_arg, source),
    };
    // chai `assert.isTrue(x)`, `isFalse`, `isNull` and `isUndefined` compare
    // with `===`.
    let single_value = single_value_matcher(method, observed_expression.as_deref())
        .filter(|_| flavor == AssertFlavor::Chai && !has_spread_argument(call));
    let (expected_value_or_variant, has_dynamic_matcher_arg) = match single_value {
        Some(expected) => {
            oracle_kind = OracleKind::ExactValue;
            oracle_strength = OracleStrength::Strong;
            (Some(expected.to_string()), false)
        }
        None => (expected_value_or_variant, has_dynamic_matcher_arg),
    };
    // RIPR-SPEC-0243 rule 9b (#18871).
    (oracle_kind, oracle_strength) = demote_boolean_projection(
        (oracle_kind, oracle_strength),
        call.arguments.first().and_then(Argument::as_expression),
        expected_arg.and_then(Argument::as_expression),
        context.projection_scope,
        method,
        false,
        source,
    );
    let oracle_confidence = derive_oracle_confidence(
        &oracle_strength,
        &expected_value_or_variant,
        error_payload.as_ref(),
    );
    let rendered_call = match &error_payload {
        Some(payload) => format!("{callee_text}(..., {})", payload.expected),
        None => format!("{callee_text}(...)"),
    };
    Some(TypeScriptAssertion {
        matcher: method.to_string(),
        argument_count: call.arguments.len(),
        line: source.line_for_offset(call.span.start as usize),
        oracle_kind,
        oracle_strength,
        mock_payload: None,
        error_payload,
        observed_start: call.arguments.first().map(|arg| arg.span().start),
        observed_file_len: None,
        observed_expression,
        expected_value_or_variant,
        has_dynamic_matcher_arg,
        dynamic_expected_text: dynamic_argument_text(
            expected_arg.filter(|_| has_dynamic_matcher_arg),
            source,
        ),
        oracle_confidence,
        rendered_call: Some(rendered_call),
        loose_number_expected,
        loose_literal_pin,
        expected_object_const: None,
        settles_subject: false,
        // ubq's `equal` is `Object.is` (#21703), and `equal` of Node's strict
        // assert is another name of its `strictEqual`.
        compares_reference_identity: (flavor == AssertFlavor::Uvu && method == "is")
            || (matches!(flavor, AssertFlavor::Ubq | AssertFlavor::NodeStrict)
                && method == "equal")
            || TypeScriptAssertion::node_assert_compares_reference_identity(method),
    })
}

/// The exact error payload of a ubq `assert.throws` / `assert.rejects` second
/// argument (#21703). A regex is tested against `error.message`, so an
/// anchored one reads as `toThrow(/^..$/)` does. An object is a partial
/// pattern whose string `message` is compared exactly, as in `node:assert`.
/// A class or an error instance stays broad.
fn ubq_error_payload(
    rejects: bool,
    arg: &Argument<'_>,
    source: &str,
) -> Option<TypeScriptErrorPayload> {
    match arg {
        Argument::RegExpLiteral(_) => Some(TypeScriptErrorPayload {
            expected: anchored_regex_payload_text(arg, source)?,
            kind: if rejects {
                TypeScriptErrorPayloadKind::RejectsThrowRegex
            } else {
                TypeScriptErrorPayloadKind::ThrowsRegex
            },
        }),
        Argument::ObjectExpression(_) => node_assert_error_payload(rejects, arg, source),
        _ => None,
    }
}

/// The exact error payload of a `node:assert` `throws` / `rejects` second
/// argument (RIPR-SPEC-0243 rule 10): a regex literal anchored with `^` and
/// `$` and no top-level alternation, an all-literal object whose
/// `message` is a string literal, or a built-in error instance with a
/// string-literal message (#17576). Anything else stays broad.
fn node_assert_error_payload(
    rejects: bool,
    arg: &Argument<'_>,
    source: &str,
) -> Option<TypeScriptErrorPayload> {
    if let Some(expected) = anchored_regex_payload_text(arg, source) {
        return Some(TypeScriptErrorPayload {
            expected,
            kind: if rejects {
                TypeScriptErrorPayloadKind::AssertRejectsRegex
            } else {
                TypeScriptErrorPayloadKind::AssertThrowsRegex
            },
        });
    }
    if let Argument::RegExpLiteral(_) = arg {
        let expected = source_text_for_argument(arg, source)?;
        super::error_payload_guard::plain_unanchored_regex_text(&expected)?;
        return Some(TypeScriptErrorPayload {
            expected,
            kind: if rejects {
                TypeScriptErrorPayloadKind::AssertRejectsContainsRegex
            } else {
                TypeScriptErrorPayloadKind::AssertThrowsContainsRegex
            },
        });
    }
    if let Some(payload) = throws_payload::node_assert_error_instance_payload(rejects, arg, source)
    {
        return Some(payload);
    }
    let Argument::ObjectExpression(object) = arg else {
        return None;
    };
    // A duplicate `message` key keeps the last value in JavaScript while the
    // guard reads the first, so exactly one string `message` is required.
    let messages: Vec<bool> = object
        .properties
        .iter()
        .filter_map(|property| match property {
            ObjectPropertyKind::ObjectProperty(property)
                if property.key.static_name().as_deref() == Some("message") =>
            {
                Some(matches!(property.value, Expression::StringLiteral(_)))
            }
            _ => None,
        })
        .collect();
    if messages != [true] {
        return None;
    }
    let expected = safe_error_object_payload_text(arg, source)?;
    Some(TypeScriptErrorPayload {
        expected,
        kind: if rejects {
            TypeScriptErrorPayloadKind::AssertRejectsObject
        } else {
            TypeScriptErrorPayloadKind::AssertThrowsObject
        },
    })
}

/// A `toThrow` pattern whose text ripr can compare with a message: one that
/// is anchored, or one that only searches for plain text (#23515).
fn message_regex_payload_text(arg: &Argument<'_>, source: &str) -> Option<String> {
    anchored_regex_payload_text(arg, source).or_else(|| {
        let Argument::RegExpLiteral(_) = arg else {
            return None;
        };
        let text = source_text_for_argument(arg, source)?;
        super::error_payload_guard::plain_unanchored_regex_text(&text).map(|_| text)
    })
}

/// Source text of a regex literal argument whose pattern is anchored with
/// `^` and an unescaped `$`, carries no unescaped `|` outside a character
/// class, and has no flags other than `u` (RIPR-SPEC-0243 rule 10). A flag
/// such as `i` would let the regex admit text ripr does not compare.
pub(crate) fn anchored_regex_payload_text(arg: &Argument<'_>, source: &str) -> Option<String> {
    let Argument::RegExpLiteral(_) = arg else {
        return None;
    };
    let text = source_text_for_argument(arg, source)?;
    let (pattern, flags) = split_regex_literal(&text)?;
    if !flags.chars().all(|flag| flag == 'u') || !regex_pattern_is_anchored(pattern) {
        return None;
    }
    Some(text)
}

/// Split `/pattern/flags` into its pattern and flags.
pub(crate) fn split_regex_literal(text: &str) -> Option<(&str, &str)> {
    let body = text.strip_prefix('/')?;
    let close = body.rfind('/')?;
    Some((&body[..close], &body[close + 1..]))
}

/// Whether a regex pattern starts with `^`, ends with an unescaped `$`, and
/// has no unescaped `|` outside a character class and no repeated wildcard
/// (`.*`, `.+`, `.{0,}`, `[\s\S]*`, `\S+`, `(?:.)*`): `/^.*$/` admits every
/// message, as a broad check does.
fn regex_pattern_is_anchored(pattern: &str) -> bool {
    let Some(inner) = pattern
        .strip_prefix('^')
        .and_then(|rest| rest.strip_suffix('$'))
    else {
        return false;
    };
    let mut escaped = false;
    let mut in_class = false;
    // The previous atom was `.`, a character class, an escaped class such
    // as `\S`, or a group.
    let mut wildcard_atom = false;
    for ch in inner.chars() {
        if escaped {
            escaped = false;
            wildcard_atom = ch.is_ascii_alphabetic();
            continue;
        }
        if in_class {
            if ch == '\\' {
                escaped = true;
            } else if ch == ']' {
                in_class = false;
                wildcard_atom = true;
            }
            continue;
        }
        match ch {
            '\\' => escaped = true,
            '[' => in_class = true,
            '|' => return false,
            '*' | '+' | '{' if wildcard_atom => return false,
            _ => {}
        }
        wildcard_atom = ch == '.' || ch == ')';
    }
    // A trailing lone backslash would escape the closing `$`.
    !escaped
}

/// Whether a top-level statement declares the name `expect` (`const`,
/// `let`, `var`, `function` or `class`). An exported declaration still
/// creates the same local binding; a re-export creates no local binding.
fn statement_declares_expect(stmt: &Statement<'_>) -> bool {
    if let Statement::ExportDefaultDeclaration(export) = stmt {
        return match &export.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(function) => function
                .id
                .as_ref()
                .is_some_and(|id| id.name.as_str() == "expect"),
            ExportDefaultDeclarationKind::ClassDeclaration(class) => class
                .id
                .as_ref()
                .is_some_and(|id| id.name.as_str() == "expect"),
            _ => false,
        };
    }
    let declaration = match stmt {
        Statement::ExportNamedDeclaration(export) => export.declaration.as_ref(),
        other => other.as_declaration(),
    };
    match declaration {
        Some(Declaration::VariableDeclaration(decl)) => {
            decl.declarations.iter().any(|declarator| {
                declarator
                    .id
                    .get_binding_identifiers()
                    .iter()
                    .any(|ident| ident.name.as_str() == "expect")
            })
        }
        Some(Declaration::FunctionDeclaration(function)) => function
            .id
            .as_ref()
            .is_some_and(|id| id.name.as_str() == "expect"),
        Some(Declaration::ClassDeclaration(class)) => class
            .id
            .as_ref()
            .is_some_and(|id| id.name.as_str() == "expect"),
        _ => false,
    }
}

/// The source text of a dynamic matcher argument (`None` for a literal or
/// no argument), kept so the classifier can read what the expected side is
/// built from.
fn dynamic_argument_text(argument: Option<&Argument<'_>>, source: &str) -> Option<String> {
    argument.and_then(|arg| source_text_for_argument(arg, source))
}

/// `(expected literal text, is dynamic)` for an optional expected argument.
fn expected_argument_metadata(
    expected_arg: Option<&Argument<'_>>,
    source: &str,
) -> (Option<String>, bool) {
    match expected_arg {
        Some(arg) if is_literal_argument(arg) => (source_text_for_argument(arg, source), false),
        Some(_) => (None, true),
        None => (None, false),
    }
}

/// chai BDD language chains that carry no assertion of their own, plus the
/// `deep` / `not` flags.
const CHAI_CHAIN_WORDS: [&str; 20] = [
    "to", "be", "been", "is", "that", "which", "and", "has", "have", "with", "at", "of", "same",
    "but", "does", "still", "also", "deep", "strict", "not",
];

/// Map a chai BDD terminal assertion to an oracle (#4547). `is_call`
/// distinguishes a method assertion (`.equal(y)`) from a property assertion
/// (`.true`); `negated` is set when the chain contains `.not`.
fn oracle_for_chai_terminal(
    terminal: &str,
    is_call: bool,
    negated: bool,
) -> (OracleKind, OracleStrength) {
    match (terminal, is_call) {
        ("equal" | "equals" | "eq" | "eql" | "eqls", true) if !negated => {
            (OracleKind::ExactValue, OracleStrength::Strong)
        }
        ("equal" | "equals" | "eq" | "eql" | "eqls", true) => {
            (OracleKind::RelationalCheck, OracleStrength::Weak)
        }
        ("throw" | "throws" | "Throw", true) => (OracleKind::BroadError, OracleStrength::Weak),
        (
            "include" | "includes" | "contain" | "contains" | "match" | "matches" | "above"
            | "below" | "least" | "most" | "lengthOf",
            true,
        ) => (OracleKind::RelationalCheck, OracleStrength::Weak),
        ("empty", false) => (OracleKind::RelationalCheck, OracleStrength::Weak),
        ("true" | "false" | "ok" | "null" | "undefined" | "exist", false) => {
            (OracleKind::SmokeOnly, OracleStrength::Smoke)
        }
        _ => (OracleKind::Unknown, OracleStrength::Unknown),
    }
}

/// Match chai's BDD `expect(actual).to.equal(expected)` shape (#4547),
/// including `.to.deep.equal(...)` / `.to.eql(...)` method assertions and
/// `.to.be.true` property assertions. The `expect` callee must be chai's or
/// Vitest's (built on chai, #19166), bound through an import, so a Jest
/// `expect` is never read as chai.
/// Any chain word or terminal outside the recognised table fails closed.
pub(crate) fn chai_expect_assertion_from_expression(
    expr: &Expression<'_>,
    source: &SourceText<'_>,
    context: &AssertionContext<'_>,
) -> Option<TypeScriptAssertion> {
    let bindings = context.bindings;
    if bindings.chai_expects.is_empty()
        && bindings.chai_modules.is_empty()
        && bindings.vitest_expects.is_empty()
    {
        return None;
    }
    let expr = match expr {
        Expression::AwaitExpression(await_expr) => &await_expr.argument,
        _ => expr,
    };
    let (terminal_member, terminal_call) = match expr {
        Expression::CallExpression(call) => match &call.callee {
            Expression::StaticMemberExpression(member) => (member, Some(call)),
            _ => return None,
        },
        Expression::StaticMemberExpression(member) => (member, None),
        _ => return None,
    };
    let terminal = terminal_member.property.name.as_str();
    // Walk the language chain back to the `expect(...)` call.
    let mut chain = Vec::new();
    let mut cursor = &terminal_member.object;
    let expect_call = loop {
        match cursor {
            Expression::StaticMemberExpression(member) => {
                let word = member.property.name.as_str();
                if !CHAI_CHAIN_WORDS.contains(&word) {
                    return None;
                }
                chain.push(word);
                cursor = &member.object;
            }
            Expression::CallExpression(call) => break call,
            _ => return None,
        }
    };
    let expect_text = bindings.chai_expect_text(&expect_call.callee)?;
    chain.reverse();
    let negated = chain.contains(&"not");
    let (mut oracle_kind, mut oracle_strength) =
        oracle_for_chai_terminal(terminal, terminal_call.is_some(), negated);
    if matches!(oracle_kind, OracleKind::Unknown) {
        return None;
    }
    // RIPR-SPEC-0243 rule 10: a non-negated chai `throw` pins the error when
    // its arguments are a string literal (substring message), a PascalCase
    // class reference, or a class followed by a string literal. A regex, an
    // instance, or any other argument stays broad.
    let error_payload = terminal_call
        .filter(|_| !negated && matches!(oracle_kind, OracleKind::BroadError))
        .and_then(|call| chai_throw_payload(&call.arguments, source));
    if error_payload.is_some() {
        oracle_kind = OracleKind::ExactErrorVariant;
        oracle_strength = OracleStrength::Strong;
    }
    let observed_expression = expect_call
        .arguments
        .first()
        .and_then(|arg| source_text_for_argument(arg, source));
    let takes_expected = matches!(
        oracle_kind,
        OracleKind::ExactValue | OracleKind::RelationalCheck
    );
    let expected_arg = terminal_call
        .and_then(|call| call.arguments.first())
        .filter(|_| takes_expected);
    // `.to.be.true`, `.false`, `.null` and `.undefined` compare with `===`.
    let single_value = single_value_matcher(terminal, observed_expression.as_deref())
        .filter(|_| terminal_call.is_none() && !negated && !has_spread_argument(expect_call));
    let (expected_value_or_variant, has_dynamic_matcher_arg) = match single_value {
        Some(expected) => {
            oracle_kind = OracleKind::ExactValue;
            oracle_strength = OracleStrength::Strong;
            (Some(expected.to_string()), false)
        }
        None => expected_argument_metadata(expected_arg, source),
    };
    // The Jest builder's exact-value caps hold for a chai equality as well
    // (RIPR-SPEC-0243 rule 9 and the two partial-check caps beside it): a
    // self-comparing dynamic expected, a top-level asymmetric matcher, and an
    // equality on a derived property (`typeof f(x)`, `[f(x)].length`) are
    // partial checks, not `exact_value`.
    if let Some(call) = terminal_call
        && matches!(oracle_kind, OracleKind::ExactValue)
        && ((has_dynamic_matcher_arg
            && self_comparing_matcher_argument(call, source, observed_expression.as_deref()))
            || call
                .arguments
                .first()
                .is_some_and(is_top_level_asymmetric_matcher_argument)
            || expect_call
                .arguments
                .first()
                .is_some_and(is_derived_property_observation))
    {
        oracle_kind = OracleKind::RelationalCheck;
        oracle_strength = OracleStrength::Weak;
    }
    // RIPR-SPEC-0243 rule 9b (#18871).
    (oracle_kind, oracle_strength) = demote_boolean_projection(
        (oracle_kind, oracle_strength),
        expect_call
            .arguments
            .first()
            .and_then(Argument::as_expression),
        expected_arg.and_then(Argument::as_expression),
        context.projection_scope,
        terminal,
        false,
        source,
    );
    let oracle_confidence = derive_oracle_confidence(
        &oracle_strength,
        &expected_value_or_variant,
        error_payload.as_ref(),
    );
    let mut rendered = format!("{expect_text}(...)");
    for word in &chain {
        rendered.push('.');
        rendered.push_str(word);
    }
    rendered.push('.');
    rendered.push_str(terminal);
    if let Some(payload) = &error_payload {
        rendered.push('(');
        rendered.push_str(&payload.expected);
        rendered.push(')');
    } else if terminal_call.is_some() {
        rendered.push_str("(...)");
    }
    let span_start = terminal_call.map_or(terminal_member.span.start, |call| call.span.start);
    Some(TypeScriptAssertion {
        matcher: terminal.to_string(),
        argument_count: terminal_call.map_or(0, |call| call.arguments.len()),
        line: source.line_for_offset(span_start as usize),
        oracle_kind,
        oracle_strength,
        mock_payload: None,
        error_payload,
        observed_start: expect_call.arguments.first().map(|arg| arg.span().start),
        observed_file_len: None,
        observed_expression,
        expected_value_or_variant,
        has_dynamic_matcher_arg,
        dynamic_expected_text: dynamic_argument_text(
            expected_arg.filter(|_| has_dynamic_matcher_arg),
            source,
        ),
        oracle_confidence,
        rendered_call: Some(rendered),
        loose_number_expected: false,
        loose_literal_pin: false,
        expected_object_const: None,
        settles_subject: false,
        compares_reference_identity: false,
    })
}

/// The pinned error payload of a chai `.throw(...)` argument list
/// (RIPR-SPEC-0243 rule 10). Fail closed on every other shape.
fn chai_throw_payload(
    arguments: &oxc_allocator::Vec<'_, Argument<'_>>,
    source: &str,
) -> Option<TypeScriptErrorPayload> {
    match arguments.as_slice() {
        [only] => {
            if let Some(expected) = safe_error_literal_payload_text(only, source) {
                Some(TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::ChaiThrowLiteral,
                })
            } else {
                safe_error_class_payload_text(only, source).map(|expected| TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::ChaiThrowClass,
                })
            }
        }
        [class, message] => {
            let class = safe_error_class_payload_text(class, source)?;
            let message = safe_error_literal_payload_text(message, source)?;
            Some(TypeScriptErrorPayload {
                expected: format!("{class}, {message}"),
                kind: TypeScriptErrorPayloadKind::ChaiThrowClassLiteral,
            })
        }
        _ => None,
    }
}

/// Unwrap the chain between `expect(...)` and the matcher call: the
/// `expect(...)` call itself plus up to two modifier hops — a `.resolves` /
/// `.rejects` async modifier and/or a `.not` negation, in either order
/// (`expect(x).not.toBe(y)`, `expect(x).rejects.not.toBe(y)`,
/// `expect(x).not.resolves.toBe(y)`; RIPR-SPEC-0243 rule 2). Returns the
/// `expect(...)` call, the async modifier when present, and whether the chain
/// is negated. Anything longer or unrecognized yields no assertion (fail
/// closed), matching the previous two-hop acceptance exactly.
pub(crate) fn expect_assertion_chain<'a>(
    inner: &'a Expression<'a>,
) -> Option<(&'a oxc_ast::ast::CallExpression<'a>, Option<&'a str>, bool)> {
    let (mut async_modifier, mut negated) = (None, false);
    let mut current = inner;
    // Two modifier hops (`.resolves.not`) plus the terminal `expect(...)`
    // match; a third hop yields no assertion.
    for _ in 0..3 {
        match current {
            Expression::CallExpression(call) if call_expression_is_expect(call) => {
                return Some((call, async_modifier, negated));
            }
            Expression::StaticMemberExpression(member) => match member.property.name.as_str() {
                "resolves" | "rejects" if async_modifier.is_none() => {
                    async_modifier = Some(member.property.name.as_str());
                    current = &member.object;
                }
                "not" if !negated => {
                    negated = true;
                    current = &member.object;
                }
                _ => return None,
            },
            _ => return None,
        }
    }
    None
}

/// RIPR-SPEC-0243 rule 2 (#8712): the capped oracle read for a negated Jest /
/// Vitest matcher. Exact and relational matchers lose their strong/exact
/// reading; the smoke list stays smoke; `toThrow*` reads broad error with no
/// exact-payload override (the caller skips the payload extraction); the mock
/// list reads weak; anything else, including snapshots, reads unknown.
fn negated_oracle_cap(matcher: &str) -> (OracleKind, OracleStrength) {
    match matcher {
        "toBe"
        | "toBeTrue"
        | "toBeFalse"
        | "toHaveSize"
        | "toEqual"
        | "toStrictEqual"
        | "toContain"
        | "toMatch"
        | "toBeGreaterThan"
        | "toBeGreaterThanOrEqual"
        | "toBeLessThan"
        | "toBeLessThanOrEqual"
        | "toHaveLength"
        | "toHaveProperty"
        | "toBeInstanceOf"
        | "toMatchObject" => (OracleKind::RelationalCheck, OracleStrength::Weak),
        "toBeTruthy" | "toBeFalsy" | "toBeDefined" | "toBeUndefined" | "toBeNull" | "toBeNaN" => {
            (OracleKind::SmokeOnly, OracleStrength::Smoke)
        }
        "toThrow" | "toThrowError" => (OracleKind::BroadError, OracleStrength::Weak),
        "toHaveBeenCalled"
        | "toHaveBeenCalledWith"
        | "toHaveBeenCalledTimes"
        | "toHaveBeenLastCalledWith"
        | "toHaveBeenNthCalledWith" => (OracleKind::MockExpectation, OracleStrength::Weak),
        _ => (OracleKind::Unknown, OracleStrength::Unknown),
    }
}

/// `expect(...)` or the soft form `expect.soft(...)` (Playwright and
/// Vitest): a soft assertion records its failure and fails the test when
/// it ends, so it separates the same versions as a hard one
/// (RIPR-SPEC-0243 rule 16).
pub(crate) fn call_expression_is_expect(call: &oxc_ast::ast::CallExpression<'_>) -> bool {
    match &call.callee {
        Expression::Identifier(ident) => ident.name.as_str() == "expect",
        Expression::StaticMemberExpression(member) => {
            member.property.name.as_str() == "soft"
                && matches!(
                    &member.object,
                    Expression::Identifier(ident) if ident.name.as_str() == "expect"
                )
        }
        _ => false,
    }
}

/// Static value of a branch or loop condition made of constant literals
/// (`false`, `0`, `0x0`, `0n`, `0x0n`, `""`, `` ` ` ``, `null`), or `None`
/// when the condition is anything else — an identifier, an env read, a call
/// or an operation (#8714). Only the honestly decidable cases are evaluated;
/// the deliberate setup-branch recursion keeps collecting under an
/// unevaluated condition and `detect_conditional_assertion_credit` discloses
/// the caveat. BigInt zero is falsy in EVERY radix (`0n`, `0x0n`, `0o0n`,
/// `0b0n`), so the raw digits are parsed with their radix prefix rather than
/// compared to the decimal spelling "0" (review on #8714).
pub(crate) fn constant_condition_value(expr: &Expression<'_>) -> Option<bool> {
    match expr {
        Expression::BooleanLiteral(boolean) => Some(boolean.value),
        // Numeric literals arrive parsed, so every radix (`0x0`, `0o0`,
        // `0b0`, legacy `00`) is already a zero value here.
        Expression::NumericLiteral(number) => Some(number.value != 0.0),
        Expression::BigIntLiteral(bigint) => Some(bigint_zero_is_falsy(
            bigint.value.as_str().trim_end_matches('n'),
        )),
        Expression::StringLiteral(string) => Some(!string.value.is_empty()),
        // A template with no interpolations is truthy exactly when its cooked
        // text is non-empty (review on #8714): `if (`abc`)` always runs,
        // `if (``) ` never does.
        Expression::TemplateLiteral(template) if template.expressions.is_empty() => {
            Some(template.quasis.iter().any(|quasi| {
                quasi
                    .value
                    .cooked
                    .as_ref()
                    .is_some_and(|cooked| !cooked.is_empty())
            }))
        }
        Expression::NullLiteral(_) => Some(false),
        _ => None,
    }
}

/// `true` when the BigInt literal's digits denote zero. Zero is falsy in
/// every radix (`0n`, `0x0n`, `0o0n`, `0b0n`), so the digits are parsed with
/// their radix prefix rather than compared to the decimal spelling "0"
/// (#8714 review). A value that overflows even `u128` is certainly non-zero,
/// so an unparseable digit string reads truthy.
fn bigint_zero_is_falsy(literal: &str) -> bool {
    let (digits, radix) = if let Some(rest) = literal
        .strip_prefix("0x")
        .or_else(|| literal.strip_prefix("0X"))
    {
        (rest, 16)
    } else if let Some(rest) = literal
        .strip_prefix("0o")
        .or_else(|| literal.strip_prefix("0O"))
    {
        (rest, 8)
    } else if let Some(rest) = literal
        .strip_prefix("0b")
        .or_else(|| literal.strip_prefix("0B"))
    {
        (rest, 2)
    } else {
        (literal, 10)
    };
    u128::from_str_radix(digits, radix) != Ok(0)
}

/// True when the argument is a call rooted at the runner's `expect` namespace
/// (`expect.any(..)`, `expect.not.stringContaining(..)`, ...): a Jest/Vitest
/// asymmetric matcher. Parentheses and TS wrappers do not hide it.
pub(crate) fn is_top_level_asymmetric_matcher_argument(arg: &Argument<'_>) -> bool {
    arg.as_expression()
        .is_some_and(is_asymmetric_matcher_expression)
}

/// [`is_top_level_asymmetric_matcher_argument`] for any expression.
pub(crate) fn is_asymmetric_matcher_expression(expression: &Expression<'_>) -> bool {
    let mut current = expression.get_inner_expression();
    let mut descended = false;
    loop {
        match current {
            Expression::CallExpression(call) => {
                descended = true;
                current = call.callee.get_inner_expression();
            }
            Expression::StaticMemberExpression(member) => {
                descended = true;
                current = member.object.get_inner_expression();
            }
            Expression::Identifier(ident) => {
                return descended && ident.name.as_str() == "expect";
            }
            _ => return false,
        }
    }
}

/// `typeof <expr>` or `<array literal>.length`: the asserted value is the
/// kind of the changed value or the size of a literal wrapper around it, not
/// the value itself. A spread element makes the length data-dependent, so only
/// a spread-free literal counts as constant.
pub(crate) fn is_derived_property_observation(arg: &Argument<'_>) -> bool {
    let Some(expression) = arg.as_expression() else {
        return false;
    };
    match expression.get_inner_expression() {
        Expression::UnaryExpression(unary) => unary.operator == oxc_ast::ast::UnaryOperator::Typeof,
        Expression::StaticMemberExpression(member) => {
            member.property.name.as_str() == "length"
                && matches!(
                    member.object.get_inner_expression(),
                    Expression::ArrayExpression(array)
                        if array.elements.iter().all(|element| {
                            !matches!(element, oxc_ast::ast::ArrayExpressionElement::SpreadElement(_))
                        })
                )
        }
        _ => false,
    }
}

/// RIPR-SPEC-0243 rule 9 (#8713): true when the matcher's single argument is
/// the same token sequence as the `expect(...)` argument. Whitespace outside
/// string literals is not part of the sequence (`expect(a).toBe( a )` is still
/// self-comparing); whitespace inside a string literal is significant, so
/// `expect("ab").toBe("a b")` is not self-comparing.
fn self_comparing_matcher_argument(
    matcher_call: &oxc_ast::ast::CallExpression<'_>,
    source: &str,
    observed: Option<&str>,
) -> bool {
    let Some(observed) = observed else {
        return false;
    };
    if matcher_call.arguments.len() != 1 {
        return false;
    }
    let Some(expected_text) = matcher_call
        .arguments
        .first()
        .and_then(|arg| source_text_for_argument(arg, source))
    else {
        return false;
    };
    normalized_token_sequence(observed) == normalized_token_sequence(&expected_text)
}

/// Token sequence with whitespace outside string literals removed. Quotes and
/// escapes inside a string literal are preserved so two spellings that differ
/// only inside a string never compare equal.
pub(crate) fn normalized_token_sequence(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut quote: Option<char> = None;
    let mut escaped = false;
    for ch in text.chars() {
        if let Some(open) = quote {
            out.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == open {
                quote = None;
            }
            continue;
        }
        match ch {
            '"' | '\'' | '`' => {
                quote = Some(ch);
                out.push(ch);
            }
            _ if ch.is_whitespace() => {}
            _ => out.push(ch),
        }
    }
    out
}

/// Read count-only observations once per related test. The classifier owns
/// the SideEffect/removed-counterpart boundary; extracted oracle evidence
/// keeps its original source spelling and equality metadata (#10174).
pub(crate) fn mock_call_count_assertions(test: &TypeScriptTest) -> Vec<bool> {
    let observed: Vec<_> = test
        .assertions
        .iter()
        .map(|assertion| {
            assertion
                .mock_payload
                .is_none()
                .then(|| assertion.observed_expression.clone())
                .flatten()
        })
        .collect();
    let count = observed.len();
    let fallback: Vec<bool> = observed
        .iter()
        .map(|text| text.as_deref().is_some_and(is_mock_call_count_expression))
        .collect();
    parse_on_worker(
        &test.file,
        &test.body_text,
        move |file, source, allocator| {
            let mut counts = vec![false; count];
            let empty = MockCountAliases::new();
            let mut pending = Vec::new();
            for (index, text) in observed.iter().enumerate() {
                let Some(text) = text else {
                    continue;
                };
                let Ok(expression) =
                    Parser::new(allocator, text, source_type_for(file)).parse_expression()
                else {
                    continue;
                };
                let path = mock_count_path(&expression, &empty, u32::MAX, 0);
                if mock_count_suffix(&path) {
                    counts[index] = true;
                } else if path.len() <= 3
                    && matches!(path.first(), Some(MockCountPart::Property(_)))
                {
                    // Only expanding the root can change a short unresolved
                    // suffix. An argument pin's longer non-count suffix cannot
                    // become a count through any alias, so it needs no body parse.
                    pending.push(index);
                }
            }
            if pending.is_empty() {
                return counts;
            }
            let aliases = mock_count_aliases(file, source, allocator);
            for index in pending {
                let Some(text) = &observed[index] else {
                    continue;
                };
                let Ok(expression) =
                    Parser::new(allocator, text, source_type_for(file)).parse_expression()
                else {
                    continue;
                };
                counts[index] =
                    mock_count_suffix(&mock_count_path(&expression, &aliases, u32::MAX, 0));
            }
            counts
        },
    )
    .unwrap_or(fallback)
}

/// `<path>.mock.callCount()`, `<path>.mock.calls.length` or a sinon/jasmine-style
/// `<path>.callCount` / `.callCount()` / `.getCalls().length` / `.args.length` /
/// `.calls.count()` on a plain
/// identifier path (no optional chaining, indexing or alias). Used only
/// when the parse worker refuses, so a worker failure cannot restore the
/// exact argument credit this demotion exists to withhold.
fn is_mock_call_count_expression(text: &str) -> bool {
    let text = text.trim();
    let Some(path) = text
        .strip_suffix(".mock.callCount()")
        .or_else(|| text.strip_suffix(".mock.calls.length"))
        .or_else(|| text.strip_suffix(".callCount()"))
        .or_else(|| text.strip_suffix(".callCount"))
        .or_else(|| text.strip_suffix(".getCalls().length"))
        .or_else(|| {
            text.strip_suffix(".args.length").filter(|receiver| {
                !is_single_call_record(receiver.rsplit('.').next().unwrap_or(receiver))
            })
        })
        .or_else(|| text.strip_suffix(".calls.count()"))
    else {
        return false;
    };
    !path.is_empty()
        && path.split('.').all(|part| {
            !part.is_empty()
                && part
                    .chars()
                    .all(|c| crate::analysis::is_name_letter(c) || c == '_' || c == '$')
        })
}

#[cfg(test)]
pub(crate) fn mock_call_count_assertion(
    assertion: &TypeScriptAssertion,
    test: &TypeScriptTest,
) -> bool {
    test.assertions
        .iter()
        .position(|found| found == assertion)
        .and_then(|index| mock_call_count_assertions(test).get(index).copied())
        .unwrap_or(false)
}

#[derive(Clone)]
enum MockCountPart {
    Property(String),
    Call,
    Opaque,
}

type MockCountAliases = std::collections::BTreeMap<String, (Vec<MockCountPart>, u32)>;

/// A unique callback-local constant denotes the same value at every use.
/// Resolve that binding identity independently of source-text mentions in
/// unused closures. This only withholds argument credit; it establishes no
/// execution order or admission. Initializer dependencies resolve independently
/// of lexical order, and nested shadowing refuses the name entirely. A callback's
/// constants retain their function or unconditional block's lexical scope.
fn mock_count_aliases(file: &Path, source: &str, allocator: &Allocator) -> MockCountAliases {
    use oxc_ast_visit::{Visit, walk};
    struct Constant {
        name: String,
        initializer: String,
        start: u32,
        end: u32,
        scope: oxc_span::Span,
    }
    struct Facts<'s> {
        source: &'s str,
        bindings: std::collections::BTreeMap<String, usize>,
        reads: std::collections::BTreeMap<String, Vec<u32>>,
        constants: Vec<Constant>,
    }
    impl Facts<'_> {
        fn collect_straight_line_constants(
            &mut self,
            statements: &[Statement<'_>],
            scope: oxc_span::Span,
        ) {
            for statement in statements {
                if let Statement::BlockStatement(block) = statement {
                    self.collect_straight_line_constants(&block.body, block.span);
                    continue;
                }
                let Statement::VariableDeclaration(declaration) = statement else {
                    continue;
                };
                if !declaration.kind.is_const() {
                    continue;
                }
                for declarator in &declaration.declarations {
                    let BindingPattern::BindingIdentifier(name) = &declarator.id else {
                        continue;
                    };
                    let Some(init) = &declarator.init else {
                        continue;
                    };
                    let span = init.span();
                    let Some(initializer) = self.source.get(span.start as usize..span.end as usize)
                    else {
                        continue;
                    };
                    self.constants.push(Constant {
                        name: name.name.to_string(),
                        initializer: initializer.to_string(),
                        start: declarator.span.start,
                        end: declarator.span.end,
                        scope,
                    });
                }
            }
        }
    }
    impl<'a> Visit<'a> for Facts<'_> {
        fn visit_binding_identifier(&mut self, node: &oxc_ast::ast::BindingIdentifier<'a>) {
            *self.bindings.entry(node.name.to_string()).or_default() += 1;
        }

        fn visit_identifier_reference(&mut self, node: &oxc_ast::ast::IdentifierReference<'a>) {
            self.reads
                .entry(node.name.to_string())
                .or_default()
                .push(node.span.start);
        }

        fn visit_function_body(&mut self, body: &oxc_ast::ast::FunctionBody<'a>) {
            // Standalone lexical blocks preserve the straight-line contract.
            // Do not descend through conditionals or loop/header declarations.
            self.collect_straight_line_constants(&body.statements, body.span);
            walk::walk_function_body(self, body);
        }
    }
    let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
    if !parsed.errors.is_empty() {
        return Default::default();
    }
    let mut facts = Facts {
        source,
        bindings: Default::default(),
        reads: Default::default(),
        constants: Vec::new(),
    };
    facts.visit_program(&parsed.program);
    let mut aliases = MockCountAliases::new();
    let empty = MockCountAliases::new();
    for constant in &facts.constants {
        if facts.bindings.get(&constant.name) != Some(&1)
            || facts.reads.get(&constant.name).is_some_and(|reads| {
                reads
                    .iter()
                    .any(|at| *at < constant.scope.start || *at >= constant.scope.end)
            })
        {
            // A unique spelling can still name an outer value outside this
            // lexical scope. Refuse it rather than let an unused block or
            // sibling closure's count alias weaken an unrelated argument pin.
            continue;
        }
        let Ok(init) =
            Parser::new(allocator, &constant.initializer, source_type_for(file)).parse_expression()
        else {
            continue;
        };
        let path = mock_count_path(&init, &empty, constant.start, 0);
        aliases.insert(constant.name.clone(), (path, constant.end));
    }
    resolve_mock_count_aliases(aliases)
}

/// Each path has at most one root alias dependency. Resolve that graph once,
/// rather than treating source order as callback execution order or repeatedly
/// parsing initializers. Cycles remain unresolved; long acyclic chains need no
/// recursive stack and retain the same bounded path suffix as direct paths.
fn resolve_mock_count_aliases(raw: MockCountAliases) -> MockCountAliases {
    let mut ready = std::collections::VecDeque::new();
    let mut waiting = std::collections::BTreeMap::<String, Vec<String>>::new();
    for (name, (path, _)) in &raw {
        if let Some(MockCountPart::Property(root)) = path.first()
            && raw.contains_key(root)
        {
            waiting.entry(root.clone()).or_default().push(name.clone());
        } else {
            ready.push_back(name.clone());
        }
    }
    let mut resolved = MockCountAliases::new();
    while let Some(name) = ready.pop_front() {
        let Some((path, end)) = raw.get(&name) else {
            continue;
        };
        let mut expanded = match path.first() {
            Some(MockCountPart::Property(root)) => resolved
                .get(root)
                .map(|(prefix, _)| {
                    let mut expanded = prefix.clone();
                    expanded.extend_from_slice(&path[1..]);
                    expanded
                })
                .unwrap_or_else(|| path.clone()),
            _ => path.clone(),
        };
        if expanded.len() > 64 {
            expanded.drain(..expanded.len() - 64);
            if let Some(first) = expanded.first_mut() {
                *first = MockCountPart::Opaque;
            }
        }
        resolved.insert(name.clone(), (expanded, *end));
        if let Some(dependents) = waiting.remove(&name) {
            ready.extend(dependents);
        }
    }
    resolved
}

fn mock_count_suffix(path: &[MockCountPart]) -> bool {
    use MockCountPart::{Call, Property};
    matches!(path, [.., Property(mock), Property(calls), Property(length)] if mock == "mock" && calls == "calls" && length == "length")
        || matches!(path, [.., Property(mock), Property(count), Call] if mock == "mock" && count == "callCount")
        // Sinon-style spies (#10174) record the count on the spy itself, so
        // there is no `.mock` segment to bind a receiver to. Fail closed: any
        // receiver whose final member is `callCount` (read or called) or whose
        // `getCalls()` length is taken is treated as a mock count. A plain
        // counter named `callCount` loses argument credit, which is a miss;
        // crediting a spy count as an exact value would be wrong credit.
        || matches!(path, [.., Property(count)] if count == "callCount")
        || matches!(path, [.., Property(count), Call] if count == "callCount")
        || matches!(path, [.., Property(calls), Call, Property(length)] if calls == "getCalls" && length == "length")
        // Sinon `spy.args.length` and Jasmine `spy.calls.count()` (#13766).
        || matches!(path, [.., Property(receiver), Property(args), Property(length)]
            if args == "args" && length == "length" && !is_single_call_record(receiver))
        || matches!(path, [.., Property(calls), Property(count), Call] if calls == "calls" && count == "count")
}

/// Sinon's one-call records (`spy.firstCall.args.length`): their `args.length`
/// is one call's arity, which discriminates an added or dropped argument, not
/// a call count (#13766). A `getCall(n)` / `mostRecent()` receiver ends in a
/// call, so the `args.length` rule above never matches it.
fn is_single_call_record(receiver: &str) -> bool {
    matches!(
        receiver,
        "firstCall" | "secondCall" | "thirdCall" | "lastCall"
    )
}

/// Retain a bounded suffix, rather than refusing long receiver paths and
/// resurrecting their exact credit. A property literally named `()` is not
/// a call; opaque receivers and dynamic keys are separate path segments.
fn mock_count_path(
    expression: &Expression<'_>,
    aliases: &MockCountAliases,
    before: u32,
    depth: usize,
) -> Vec<MockCountPart> {
    use MockCountPart::{Call, Opaque, Property};
    if depth > 64 {
        return vec![Opaque];
    }
    let (object, key) = match expression.get_inner_expression() {
        Expression::Identifier(name) => {
            return aliases
                .get(name.name.as_str())
                .filter(|(_, end)| *end < before)
                .map_or_else(
                    || vec![Property(name.name.to_string())],
                    |(path, _)| path.clone(),
                );
        }
        Expression::StaticMemberExpression(member) => {
            (&member.object, Property(member.property.name.to_string()))
        }
        Expression::ComputedMemberExpression(member) => {
            (&member.object, mock_count_key(&member.expression))
        }
        Expression::CallExpression(call) => (
            &call.callee,
            if call.arguments.is_empty() {
                Call
            } else {
                Opaque
            },
        ),
        Expression::ChainExpression(chain) => match &chain.expression {
            oxc_ast::ast::ChainElement::StaticMemberExpression(member) => {
                (&member.object, Property(member.property.name.to_string()))
            }
            oxc_ast::ast::ChainElement::ComputedMemberExpression(member) => {
                (&member.object, mock_count_key(&member.expression))
            }
            oxc_ast::ast::ChainElement::CallExpression(call) => (
                &call.callee,
                if call.arguments.is_empty() {
                    Call
                } else {
                    Opaque
                },
            ),
            oxc_ast::ast::ChainElement::TSNonNullExpression(inner) => {
                return mock_count_path(&inner.expression, aliases, before, depth + 1);
            }
            _ => return vec![Opaque],
        },
        _ => return vec![Opaque],
    };
    let mut path = mock_count_path(object, aliases, before, depth + 1);
    if path.len() >= 64 {
        path.remove(0);
        if let Some(first) = path.first_mut() {
            // The retained front is now a member, not a lexical root. Do
            // not invent alias dependencies from a truncated receiver.
            *first = Opaque;
        }
    }
    path.push(key);
    path
}

fn mock_count_key(expression: &Expression<'_>) -> MockCountPart {
    match expression.get_inner_expression() {
        Expression::StringLiteral(key) => MockCountPart::Property(key.value.to_string()),
        _ => MockCountPart::Opaque,
    }
}

pub(crate) fn mock_payload_from_assertion(
    matcher: &str,
    expect_call: &oxc_ast::ast::CallExpression<'_>,
    matcher_call: &oxc_ast::ast::CallExpression<'_>,
    source: &str,
) -> Option<TypeScriptMockPayload> {
    let target = safe_mock_target_text(expect_call.arguments.first()?, source)?;
    match matcher {
        // Every argument must be a literal; the payload text joins them as
        // written (RIPR-SPEC-0247 rule 1 reads two-argument calls too).
        "toHaveBeenCalledWith" if !matcher_call.arguments.is_empty() => {
            let expected = matcher_call
                .arguments
                .iter()
                .map(|argument| safe_mock_expected_argument_text(argument, source))
                .collect::<Option<Vec<_>>>()?
                .join(", ");
            Some(TypeScriptMockPayload {
                target,
                expected,
                kind: TypeScriptMockPayloadKind::CalledWith,
            })
        }
        "toHaveBeenCalledTimes" if matcher_call.arguments.len() == 1 => {
            let expected = safe_mock_call_count_text(matcher_call.arguments.first()?, source)?;
            Some(TypeScriptMockPayload {
                target,
                expected,
                kind: TypeScriptMockPayloadKind::CalledTimes,
            })
        }
        _ => None,
    }
}

pub(crate) fn error_payload_from_assertion(
    matcher: &str,
    async_modifier: Option<&str>,
    matcher_call: &oxc_ast::ast::CallExpression<'_>,
    source: &str,
) -> Option<TypeScriptErrorPayload> {
    match (async_modifier, matcher) {
        (None, "toThrow" | "toThrowError") if matcher_call.arguments.len() == 1 => {
            let arg = matcher_call.arguments.first()?;
            // Priority: string literal > object literal > class/constructor ref.
            // Fail-closed: any form we can't confirm is exact stays None (→ BroadError).
            if let Some(expected) = message_regex_payload_text(arg, source) {
                Some(TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::ThrowsRegex,
                })
            } else if let Some(expected) = safe_error_literal_payload_text(arg, source) {
                Some(TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::ThrowsLiteral,
                })
            } else if let Some(expected) = safe_error_object_payload_text(arg, source) {
                Some(TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::ThrowsObject,
                })
            } else {
                safe_error_class_payload_text(arg, source).map(|expected| TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::ThrowsClass,
                })
            }
        }
        (Some("rejects"), "toThrow" | "toThrowError") if matcher_call.arguments.len() == 1 => {
            let arg = matcher_call.arguments.first()?;
            if let Some(expected) = message_regex_payload_text(arg, source) {
                Some(TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::RejectsThrowRegex,
                })
            } else if let Some(expected) = safe_error_literal_payload_text(arg, source) {
                Some(TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::RejectsThrowLiteral,
                })
            } else if let Some(expected) = safe_error_object_payload_text(arg, source) {
                Some(TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::RejectsThrowObject,
                })
            } else {
                safe_error_class_payload_text(arg, source).map(|expected| TypeScriptErrorPayload {
                    expected,
                    kind: TypeScriptErrorPayloadKind::RejectsThrowClass,
                })
            }
        }
        (Some("rejects"), "toMatchObject") if matcher_call.arguments.len() == 1 => {
            let expected = safe_error_object_payload_text(matcher_call.arguments.first()?, source)?;
            Some(TypeScriptErrorPayload {
                expected,
                kind: TypeScriptErrorPayloadKind::RejectsMatchObject,
            })
        }
        _ => None,
    }
}

/// RIPR-SPEC-0249: the class a value `toBeInstanceOf(Class)` names, when
/// the argument is one PascalCase identifier. `.rejects` observes the error,
/// not the returned value, so it names none.
fn instance_class_argument(
    matcher: &str,
    async_modifier: Option<&str>,
    matcher_call: &oxc_ast::ast::CallExpression<'_>,
) -> Option<String> {
    if matcher != "toBeInstanceOf"
        || async_modifier == Some("rejects")
        || matcher_call.arguments.len() != 1
    {
        return None;
    }
    match matcher_call.arguments.first()? {
        Argument::Identifier(ident)
            if ident
                .name
                .as_str()
                .chars()
                .next()
                .is_some_and(|c| c.is_ascii_uppercase()) =>
        {
            Some(ident.name.to_string())
        }
        _ => None,
    }
}

/// A string literal, or a template literal with no `${...}` substitution
/// (#18987): that template is exactly a string, so the message guards read
/// it the same way. A template holding a backslash or a line break stays
/// broad, so no escape or multi-line raw text reaches the text guards.
pub(crate) fn safe_error_literal_payload_text(arg: &Argument<'_>, source: &str) -> Option<String> {
    match arg {
        Argument::StringLiteral(_) => source_text_for_argument(arg, source),
        Argument::TemplateLiteral(template) if template.expressions.is_empty() => {
            let text = source_text_for_argument(arg, source)?;
            let inner = text.strip_prefix('`')?.strip_suffix('`')?;
            (!inner.contains(['`', '\\', '\n', '\r'])).then_some(text)
        }
        _ => None,
    }
}

pub(crate) fn safe_error_object_payload_text(arg: &Argument<'_>, source: &str) -> Option<String> {
    match arg {
        Argument::ObjectExpression(object) if safe_mock_expected_object(object) => {
            source_text_for_argument(arg, source)
        }
        _ => None,
    }
}

/// Extract a safe class / constructor reference from a `.toThrow(Arg)` argument.
///
/// Accepts only identifier or dotted-member-path expressions where **every
/// segment** is a safe JavaScript identifier AND **the first segment starts
/// with an ASCII uppercase letter** (the conventional PascalCase signal for
/// error class names: `TypeError`, `AuthError`, `http.NotFoundError`).
///
/// The uppercase-first guard is the fail-closed gate that prevents upgrading
/// `.toThrow(message)` where `message` is a plain camelCase variable.
/// We cannot distinguish a class reference from a variable reference via the
/// AST alone, so we conservatively treat only PascalCase paths as exact
/// constructor assertions.
///
/// Fail-closed: template literals, call expressions, dynamic computed members,
/// lowercase-first paths, and any non-path expression return `None`, keeping
/// the oracle at BroadError (weak strength).
pub(crate) fn safe_error_class_payload_text(arg: &Argument<'_>, source: &str) -> Option<String> {
    let text = source_text_for_argument(arg, source)?;
    if !is_safe_javascript_member_path(&text) {
        return None;
    }
    // Require the first segment to start with an uppercase ASCII letter.
    // This is the conventional PascalCase signal for error class names and
    // prevents camelCase variable references from being promoted.
    let first_segment = text.split('.').next().unwrap_or("");
    first_segment
        .chars()
        .next()
        .is_some_and(|ch| ch.is_ascii_uppercase())
        .then_some(text)
}

pub(crate) fn safe_mock_target_text(arg: &Argument<'_>, source: &str) -> Option<String> {
    let text = source_text_for_argument(arg, source)?;
    is_safe_javascript_member_path(&text).then_some(text)
}

pub(crate) fn safe_mock_expected_argument_text(arg: &Argument<'_>, source: &str) -> Option<String> {
    safe_mock_expected_argument(arg).then(|| source_text_for_argument(arg, source))?
}

pub(crate) fn safe_mock_call_count_text(arg: &Argument<'_>, source: &str) -> Option<String> {
    matches!(arg, Argument::NumericLiteral(_)).then(|| source_text_for_argument(arg, source))?
}

pub(crate) fn source_text_for_argument(arg: &Argument<'_>, source: &str) -> Option<String> {
    let span = arg.span();
    Some(
        source
            .get(span.start as usize..span.end as usize)?
            .trim()
            .to_string(),
    )
}

pub(crate) fn safe_mock_expected_argument(arg: &Argument<'_>) -> bool {
    match arg {
        Argument::StringLiteral(_)
        | Argument::NumericLiteral(_)
        | Argument::BooleanLiteral(_)
        | Argument::NullLiteral(_) => true,
        Argument::ObjectExpression(object) => safe_mock_expected_object(object),
        _ => false,
    }
}

pub(crate) fn safe_mock_expected_object(object: &oxc_ast::ast::ObjectExpression<'_>) -> bool {
    object.properties.iter().all(|property| match property {
        ObjectPropertyKind::ObjectProperty(property) => {
            !property.computed
                && !property.shorthand
                && safe_mock_expected_object_key(&property.key)
                && safe_mock_expected_object_value(&property.value)
        }
        ObjectPropertyKind::SpreadProperty(_) => false,
    })
}

pub(crate) fn safe_mock_expected_object_key(key: &PropertyKey<'_>) -> bool {
    matches!(
        key,
        PropertyKey::StaticIdentifier(_)
            | PropertyKey::StringLiteral(_)
            | PropertyKey::NumericLiteral(_)
    )
}

pub(crate) fn safe_mock_expected_object_value(value: &Expression<'_>) -> bool {
    matches!(
        value,
        Expression::StringLiteral(_)
            | Expression::NumericLiteral(_)
            | Expression::BooleanLiteral(_)
            | Expression::NullLiteral(_)
    )
}

pub(crate) fn is_safe_javascript_member_path(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && !text.starts_with('.')
        && !text.ends_with('.')
        && text
            .split('.')
            .all(|segment| is_safe_javascript_identifier(segment.trim()))
}

pub(crate) fn is_safe_javascript_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first == '_' || first == '$' || first.is_alphabetic())
        && chars.all(is_javascript_identifier_char)
}

/// Returns `true` if the `Argument` is a concrete resolvable literal
/// (string, number, boolean, null, a sign applied directly to a numeric
/// literal, or a safe all-literal object).
/// Returns `false` for variables, function calls, computed expressions,
/// template literals, arrays, etc.
pub(crate) fn is_literal_argument(arg: &Argument<'_>) -> bool {
    match arg {
        Argument::StringLiteral(_)
        | Argument::NumericLiteral(_)
        | Argument::BooleanLiteral(_)
        | Argument::NullLiteral(_) => true,
        Argument::ObjectExpression(object) => safe_mock_expected_object(object),
        // oxc represents `-1` / `+1` as unary operators over a NumericLiteral,
        // not as a negative NumericLiteral node. Accept only that shape:
        // `-x`, `-f()`, `!true`, and parenthesized or nested unaries stay
        // dynamic (#7647).
        Argument::UnaryExpression(unary)
            if matches!(
                unary.operator,
                oxc_ast::ast::UnaryOperator::UnaryNegation | oxc_ast::ast::UnaryOperator::UnaryPlus
            ) && matches!(unary.argument, Expression::NumericLiteral(_)) =>
        {
            true
        }
        // Template literals, identifiers, call expressions, member expressions,
        // remaining unary/binary expressions, array expressions, spread
        // elements, etc. are all treated as dynamic / non-resolvable.
        _ => false,
    }
}

/// A string, number, boolean or `null` literal, or a sign applied directly to
/// a numeric literal: the scalar spellings of [`is_literal_argument`], without
/// its object case.
pub(crate) fn is_scalar_literal_argument(arg: &Argument<'_>) -> bool {
    !matches!(arg, Argument::ObjectExpression(_)) && is_literal_argument(arg)
}

/// Only flat, dense arrays of string literals qualify, including `[]`.
pub(super) fn string_or_string_array(value: &Expression<'_>) -> bool {
    match value {
        Expression::StringLiteral(_) => true,
        Expression::ArrayExpression(array) => array
            .elements
            .iter()
            .all(|item| matches!(item.as_expression(), Some(Expression::StringLiteral(_)))),
        _ => false,
    }
}

/// An array literal whose elements are all scalar literals or nested
/// all-literal arrays. Holes, spreads, identifiers, calls and objects keep the
/// array dynamic.
pub(crate) fn is_literal_array_argument(arg: &Argument<'_>) -> bool {
    match arg {
        Argument::ArrayExpression(array) => literal_array_elements(array),
        _ => false,
    }
}

pub(super) fn literal_array_elements(array: &oxc_ast::ast::ArrayExpression<'_>) -> bool {
    use oxc_ast::ast::ArrayExpressionElement as Element;
    array.elements.iter().all(|element| match element {
        Element::StringLiteral(_)
        | Element::NumericLiteral(_)
        | Element::BooleanLiteral(_)
        | Element::NullLiteral(_) => true,
        Element::ArrayExpression(inner) => literal_array_elements(inner),
        Element::UnaryExpression(unary) => {
            matches!(
                unary.operator,
                oxc_ast::ast::UnaryOperator::UnaryNegation | oxc_ast::ast::UnaryOperator::UnaryPlus
            ) && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        _ => false,
    })
}

/// An array or object literal built only from scalar literals, signed numeric
/// literals and nested all-literal arrays and objects (#11255), such as
/// `{ _: [], name: "John" }`, `{ a: { b: "c" } }` or `["~/a.jpg", "~b.jpg"]`.
/// Identifiers, calls, spreads, holes, computed or shorthand keys, getters,
/// methods, template literals, parenthesized or `as` expressions and a
/// `__proto__` key keep the value dynamic.
pub(crate) fn is_literal_container_argument(arg: &Argument<'_>) -> bool {
    match arg {
        Argument::ArrayExpression(array) => literal_container_array(array),
        Argument::ObjectExpression(object) => literal_container_object(object),
        _ => false,
    }
}

/// An array or object literal built only from [`is_literal_container_argument`]'s
/// literal vocabulary, as an expression (a table-row cell).
pub(crate) fn is_literal_container_expression(value: &Expression<'_>) -> bool {
    matches!(
        value,
        Expression::ArrayExpression(_) | Expression::ObjectExpression(_)
    ) && literal_container_value(value)
}

/// A literal on the left alone is insufficient: the matcher argument
/// itself can read captured state, as in `expect(1).toBe(log.length)`.
pub(super) fn compares_fixed_literals(assertion: &TypeScriptAssertion, file: &Path) -> bool {
    if assertion.oracle_kind != OracleKind::ExactValue
        || !matches!(
            assertion.matcher.as_str(),
            "toBe" | "toEqual" | "toStrictEqual"
        )
        || assertion.has_dynamic_matcher_arg
        || assertion.dynamic_expected_text.is_some()
    {
        return false;
    }
    let (Some(actual), Some(expected)) = (
        assertion.observed_expression.as_deref(),
        assertion.expected_value_or_variant.as_deref(),
    ) else {
        return false;
    };
    // Keep ordinary calls and local or member reads off the parser path.
    let actual = actual.trim();
    if !matches!(actual, "true" | "false" | "null")
        && !actual.starts_with(['{', '[', '(', '\'', '"', '+', '-', '.'])
        && !actual.starts_with(|c: char| c.is_ascii_digit())
    {
        return false;
    }
    // Parse both operands under the same nesting budget and literal grammar.
    let pair = format!("[{actual}, {expected}]");
    parse_on_worker(file, &pair, |file, text, allocator| {
        let Ok(Expression::ArrayExpression(array)) =
            Parser::new(allocator, text, source_type_for(file)).parse_expression()
        else {
            return false;
        };
        array.span.end as usize == text.len()
            && array.elements.len() == 2
            && array.elements.iter().all(|element| {
                element
                    .as_expression()
                    .is_some_and(|value| literal_container_value(value) || literal_sum(value, 0))
            })
    })
    .unwrap_or(false)
}

/// `1 + 1` or `'a' + 'b'`: arithmetic over primitive literals only, so the value
/// is fixed too (#20694). The depth limit keeps a very long chain off the stack.
fn literal_sum(value: &Expression<'_>, depth: usize) -> bool {
    match value.without_parentheses() {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::BinaryExpression(binary) => {
            depth < 16
                && binary.operator.is_arithmetic()
                && literal_sum(&binary.left, depth + 1)
                && literal_sum(&binary.right, depth + 1)
        }
        _ => false,
    }
}

fn literal_container_array(array: &oxc_ast::ast::ArrayExpression<'_>) -> bool {
    array
        .elements
        .iter()
        .all(|element| element.as_expression().is_some_and(literal_container_value))
}

fn literal_container_object(object: &oxc_ast::ast::ObjectExpression<'_>) -> bool {
    object.properties.iter().all(|property| match property {
        ObjectPropertyKind::ObjectProperty(property) => {
            !property.computed
                && !property.shorthand
                && !property.method
                && matches!(property.kind, oxc_ast::ast::PropertyKind::Init)
                && safe_mock_expected_object_key(&property.key)
                && !matches!(&property.key, PropertyKey::StaticIdentifier(id) if id.name == "__proto__")
                && !matches!(&property.key, PropertyKey::StringLiteral(text) if text.value == "__proto__")
                && literal_container_value(&property.value)
        }
        ObjectPropertyKind::SpreadProperty(_) => false,
    })
}

fn literal_container_value(value: &Expression<'_>) -> bool {
    match value {
        Expression::StringLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_) => true,
        Expression::UnaryExpression(unary) => {
            matches!(
                unary.operator,
                oxc_ast::ast::UnaryOperator::UnaryNegation | oxc_ast::ast::UnaryOperator::UnaryPlus
            ) && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        Expression::ArrayExpression(array) => literal_container_array(array),
        Expression::ObjectExpression(object) => literal_container_object(object),
        _ => false,
    }
}

/// Extract the expected value or variant from the first matcher argument.
///
/// Returns `(Some(text), false)` when the argument is a concrete literal.
/// Returns `(None, true)` when the argument exists but is a non-literal
/// dynamic expression (triggers `typescript_dynamic_assertion_unresolved`).
/// Returns `(None, false)` when the matcher takes no argument (e.g.
/// `toThrow()` with no arg, `toBeTruthy()`) or is an error/mock payload
/// (already extracted separately).
pub(crate) fn extract_matcher_expected_value(
    matcher: &str,
    error_payload: &Option<TypeScriptErrorPayload>,
    matcher_call: &oxc_ast::ast::CallExpression<'_>,
    source: &str,
) -> (Option<String>, bool) {
    // Error payloads are already extracted and stored on `error_payload`.
    // Don't double-extract — return (None, false) to avoid confusion.
    if error_payload.is_some() {
        return (None, false);
    }

    // Matchers that take no meaningful scalar argument for oracle metadata.
    // Their "oracle value" is the existence of the call, not an argument text.
    let no_scalar_arg_matchers = [
        "toBeTruthy",
        "toBeFalsy",
        "toBeDefined",
        "toBeUndefined",
        "toBeNull",
        "toBeNaN",
        "toHaveBeenCalled",
        "toMatchSnapshot",
        "toMatchInlineSnapshot",
        "toHaveBeenCalledTimes",
        "toHaveBeenCalledWith",
        "toHaveBeenLastCalledWith",
        "toHaveBeenNthCalledWith",
    ];
    if no_scalar_arg_matchers.contains(&matcher) {
        return (None, false);
    }

    // For the matchers that DO take a scalar expected-value argument.
    let Some(first_arg) = matcher_call.arguments.first() else {
        // No argument — toThrow() with no arg, etc.
        return (None, false);
    };

    // The whole-value matchers require the same object-key checks at every
    // depth (#11255). The generic literal reader also accepts flat objects
    // and would treat a prototype setter as an ordinary expected property.
    // `toMatchObject` keeps the generic reader for a flat object: its listed
    // own fields are read key by key (RIPR-SPEC-0250), which already leaves
    // a colon `__proto__` setter out and still pins a sibling own field.
    let literal = match matcher {
        "toEqual" | "toStrictEqual" => {
            is_scalar_literal_argument(first_arg) || is_literal_container_argument(first_arg)
        }
        "toMatchObject" => {
            is_literal_argument(first_arg) || is_literal_container_argument(first_arg)
        }
        _ => is_literal_argument(first_arg),
    };
    if literal {
        let text = source_text_for_argument(first_arg, source);
        (text, false)
    } else {
        // Dynamic / non-literal argument — cannot resolve to a concrete value.
        (None, true)
    }
}

/// Derive the oracle confidence level from oracle strength and whether the
/// expected value was resolved to a concrete literal.
pub(crate) fn derive_oracle_confidence(
    strength: &OracleStrength,
    expected_value_or_variant: &Option<String>,
    error_payload: Option<&TypeScriptErrorPayload>,
) -> OracleConfidence {
    // Error messages live on the payload. Keep them out of the ordinary
    // expected value, which the classifier uses to compare returned values.
    let literal_message = matches!(
        error_payload.map(|payload| payload.kind),
        Some(
            TypeScriptErrorPayloadKind::ThrowsLiteral
                | TypeScriptErrorPayloadKind::RejectsThrowLiteral
                | TypeScriptErrorPayloadKind::ChaiThrowLiteral
        )
    );
    match strength {
        OracleStrength::Strong if expected_value_or_variant.is_some() || literal_message => {
            OracleConfidence::High
        }
        OracleStrength::Strong | OracleStrength::Medium => OracleConfidence::Medium,
        OracleStrength::Weak | OracleStrength::Smoke => OracleConfidence::Low,
        OracleStrength::Unknown | OracleStrength::None => OracleConfidence::Unknown,
    }
}

pub(crate) fn assertion_oracle_text(assertion: &TypeScriptAssertion) -> String {
    if let Some(mock_payload) = &assertion.mock_payload {
        return mock_payload.oracle_text();
    }
    // chai and `node:assert` render their own call (with its real receiver
    // and any rule-10 payload); only the Jest shape leaves it unset.
    if let Some(rendered_call) = &assertion.rendered_call {
        return rendered_call.clone();
    }
    if let Some(error_payload) = &assertion.error_payload {
        return error_payload.oracle_text();
    }
    if is_execution_context_assertion_matcher(&assertion.matcher) {
        return format!("t.{}(...)", assertion.matcher);
    }
    if matches!(assertion.matcher.as_str(), "toThrow" | "toThrowError")
        && assertion.argument_count == 0
    {
        format!("expect(...).{}()", assertion.matcher)
    } else {
        format!("expect(...).{}(...)", assertion.matcher)
    }
}

pub(crate) fn is_execution_context_assertion_matcher(matcher: &str) -> bool {
    matches!(
        matcher,
        "is" | "not"
            | "equal"
            | "notEqual"
            | "strictEqual"
            | "notStrictEqual"
            | "deepEqual"
            | "notDeepEqual"
            | "true"
            | "false"
            | "truthy"
            | "falsy"
            | "pass"
            | "fail"
            | "assert"
            | "ok"
            | "notOk"
            | "throws"
            | "throwsAsync"
            | "notThrows"
            | "notThrowsAsync"
            | "regex"
            | "notRegex"
            | "like"
            | "notLike"
    )
}

/// Emit the additive oracle metadata evidence lines for an assertion
/// (RIPR-SPEC-0085 §PR5).
///
/// Lines emitted (all additive, none replace existing fields):
/// - `typescript_oracle_observed: <expr>` — the `expect(<expr>)` argument.
/// - `typescript_oracle_expected: <value>` — matcher arg when it is a literal.
/// - `typescript_oracle_confidence: <level>` — derived confidence.
/// - `typescript_oracle_evidence_ref: <file>:<line>` — AST call site.
pub(crate) fn oracle_metadata_evidence_lines(
    assertion: &TypeScriptAssertion,
    test_file: &Path,
    evidence_line: usize,
) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(observed) = &assertion.observed_expression {
        lines.push(format!("typescript_oracle_observed: {observed}"));
    }
    if let Some(expected) = &assertion.expected_value_or_variant {
        lines.push(format!("typescript_oracle_expected: {expected}"));
    }
    lines.push(format!(
        "typescript_oracle_confidence: {}",
        assertion.oracle_confidence.as_str()
    ));
    lines.push(format!(
        "typescript_oracle_evidence_ref: {}:{}",
        normalized_path(test_file),
        evidence_line
    ));
    lines
}

/// Collect additive oracle metadata evidence lines from oracle-eligible
/// related test candidates (RIPR-SPEC-0085 §PR5).
///
/// Emits lines for the single strongest assertion (by `oracle_strength` rank)
/// across all oracle-eligible related tests whose oracle kind can observe the
/// changed probe family (`ts_oracle_kind_matches_seam`, RIPR-SPEC-0104).
/// Heuristic-only candidates are excluded — they are not oracle-eligible and
/// cannot produce oracle metadata.
///
/// The family filter matters because these lines are what the repair-packet
/// projection borrows as its oracle target (RIPR-SPEC-0087 G-C). Borrowing a
/// wrong-family assertion — e.g. `expect(parse('10')).toBe(10)` for a newly
/// added `throw` — produced a "complete" packet whose repair action restated an
/// assertion that cannot observe the change.
///
/// Returns an empty `Vec` when no candidate observes an owner call or no
/// family-matching assertions with metadata exist.
pub(crate) fn collect_oracle_metadata_evidence_lines(
    probe_family: &ProbeFamily,
    candidates: &[TypeScriptRelatedCandidate<'_>],
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    sources: Option<&std::collections::HashMap<PathBuf, String>>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    // Candidates observing an owner-name call: trusted relations by
    // construction, plus gate-denied relations whose test still calls the
    // owner by name — assertion classification is independent of relation
    // credit (see `candidate_observes_owner_call`).
    let selected_assertions = || {
        candidates
            .iter()
            .filter(|candidate| candidate_observes_owner_call(candidate))
            // Each test contributes the assertion its related-test row shows
            // (#5525), so the metadata and the row never describe different
            // assertions of one test; across tests the last strongest wins, the
            // same rule the repair packet uses to pick its target row.
            .filter_map(|candidate| {
                select_family_relevant_assertion(&candidate.test.assertions, Some(probe_family))
                    .assertion()
                    .map(|assertion| (assertion, candidate))
            })
    };
    let strongest_assertion_with_file =
        selected_assertions().max_by_key(|(assertion, _)| assertion.oracle_strength.rank());

    match strongest_assertion_with_file {
        Some((assertion, candidate)) => {
            let test = candidate.test;
            let mut lines = oracle_metadata_evidence_lines(
                assertion,
                &test.file,
                test.evidence_line(assertion),
            );
            let repair_lines = repair_callable_evidence(
                assertion,
                test,
                owner,
                reexport_index,
                sources,
                alias_map,
                workspace_root,
            );
            // RIPR-SPEC-0243 rule 9c (#21887): a repair shape that calls an
            // `async` owner has to await the call. A value held in a local
            // needs this even when no callable is established for the shape.
            if let Some(result) = super::pending_promise_guard::owner_async_result(owner, sources) {
                lines.push(format!(
                    "typescript_repair_call_result: {}",
                    result.evidence_value()
                ));
                if let Some(state) = super::pending_promise_guard::observed_value_state(
                    candidate,
                    assertion,
                    owner,
                    reexport_index,
                    alias_map,
                    workspace_root,
                ) {
                    lines.push(format!("typescript_repair_observed_result: {state}"));
                }
            }
            lines.extend(repair_lines);
            let aliases: Vec<String> =
                named_import_owner_locals(test, owner, alias_map, workspace_root)
                    .into_iter()
                    .map(str::to_string)
                    .chain(
                        reexport_owner_call_locals(
                            test,
                            owner,
                            reexport_index,
                            alias_map,
                            workspace_root,
                        )
                        .into_iter()
                        .map(|local| local.to_string()),
                    )
                    .chain(default_import_locals(
                        test,
                        owner,
                        alias_map,
                        workspace_root,
                    ))
                    .collect();
            let local_call =
                super::observed_local_call::observed_local_call(test, assertion, owner, &aliases);
            let observed_call = local_call
                .as_deref()
                .or(assertion.observed_expression.as_deref());
            if *probe_family == ProbeFamily::Predicate
                && candidate.relation.uses_oracle()
                && let Some(observed) = observed_call
                && observed.matches('(').nth(1).is_some()
                && selected_calls_nested_owner(
                    observed,
                    test,
                    owner,
                    reexport_index,
                    alias_map,
                    workspace_root,
                )
            {
                lines.push(format!(
                    "typescript_oracle_nested_owner_call: {}",
                    owner.name
                ));
            }
            if let Some(call) = &local_call {
                lines.push(format!("typescript_oracle_local_call: {call}"));
            }
            // The packet may target another test with an equally strong
            // assertion, so each of them states this for itself.
            let rows: Vec<_> = selected_assertions()
                .filter(|(row, _)| row.oracle_strength.rank() == assertion.oracle_strength.rank())
                .map(|(row, candidate)| (candidate.test, row))
                .collect();
            for (index, reason) in super::observed_local_call::second_checks(&rows, sources) {
                let (test, row) = rows[index];
                lines.push(format!(
                    "typescript_oracle_second_check: {reason} {}:{}",
                    normalized_path(&test.file),
                    test.evidence_line(row)
                ));
            }
            lines
        }
        None => Vec::new(),
    }
}

/// The names a default import gives an owner that is its module's default
/// export.
fn default_import_locals(
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    test.imports_in_file
        .iter()
        .filter(|import| {
            owner.exported_as_default
                && !import.namespace
                && import.imported.as_deref() == Some("default")
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        })
        .map(|import| import.local.clone())
        .collect()
}

/// Resolve the selected test call before using a renamed import or namespace
/// member in a repair. The public finding retains the production owner.
fn repair_callable_evidence(
    assertion: &TypeScriptAssertion,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    reexport_index: &ReExportIndex,
    sources: Option<&std::collections::HashMap<PathBuf, String>>,
    alias_map: Option<&TsAliasMap>,
    workspace_root: Option<&Path>,
) -> Vec<String> {
    let Some(observed) = assertion.observed_expression.as_deref() else {
        return Vec::new();
    };
    // Beside a check that names no thrown error, the repair calls the owner as
    // if it returned its value. A test that waits for a promise says it may
    // not, so an index import does not complete that repair. Nor does it in a
    // test with a `return`, after which nothing runs.
    let waits_or_returns = || {
        let body = super::classifier::ts_mask_literals_and_comments(&test.body_text);
        ["await", ".resolves", ".rejects", ".then("]
            .iter()
            .any(|wait| body.contains(wait))
            || super::throw_reach::holds_return(&body)
    };
    let index_import_completes = assertion.error_payload.is_some() || !waits_or_returns();
    let imports: Vec<_> = test
        .imports_in_file
        .iter()
        .filter(|import| {
            !import.namespace
                && import
                    .imported
                    .as_deref()
                    .is_some_and(|imported| match imported {
                        name if name == owner.name => {
                            super::related_tests::import_of_owner_name_reaches_declaration(
                                imported, owner,
                            )
                        }
                        "default" => owner.exported_as_default && !owner.commonjs_whole_function,
                        _ => false,
                    })
                && (import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
                    // The package's index file hands on the owner's own name.
                    || import.imported.as_deref() == Some(owner.name.as_str())
                        && index_import_completes
                        && reexport_index.resolve_to_owner(
                            test,
                            &import.source,
                            &owner.name,
                            owner,
                            alias_map,
                            workspace_root,
                        ))
        })
        .collect();
    let erased: std::collections::BTreeSet<_> = test
        .type_only_import_locals
        .iter()
        .filter(|name| !imports.iter().any(|import| import.local == **name))
        .cloned()
        .collect();
    let test_source = sources.and_then(|files| files.get(&test.file));
    let namespaces: std::collections::BTreeSet<_> = test
        .imports_in_file
        .iter()
        .filter(|import| import.namespace && import.imported.is_none())
        .filter(|import| {
            test.imports_in_file
                .iter()
                .filter(|other| other.local == import.local)
                .count()
                == 1
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        })
        .filter(|import| {
            test.namespace_member_calls_in_file()
                .any(|(local, member)| local == &import.local && member == &owner.name)
                || (observed.starts_with(&format!("{}.{}(", import.local, owner.name))
                    && test_source.is_some_and(|source| {
                        tests_extract::namespace_repair_member_in_file(
                            &test.file,
                            source,
                            import,
                            &owner.name,
                        )
                    }))
        })
        .map(|import| import.local.clone())
        .collect();
    let receivers: std::collections::BTreeSet<_> = test
        .imports_in_file
        .iter()
        .filter(|import| import.namespace && import.imported.is_none())
        .map(|import| import.local.clone())
        .collect();
    let has_owner_import = !imports.is_empty()
        || test.imports_in_file.iter().any(|import| {
            import.namespace
                && import.imported.is_none()
                && import_source_matches_owner(import, &test.file, owner, alias_map, workspace_root)
        });
    let direct_callable = has_owner_import
        && matches!(
            owner.owner_kind,
            OwnerKind::Function | OwnerKind::ArrowFunction | OwnerKind::Component
        );
    let aliases = imports
        .iter()
        .filter(|import| import.local != owner.name)
        .map(|import| import.local.clone())
        .collect();
    let member_name = owner.name.clone();
    let referenced = erased.clone();
    let (needs_binding, plain_owner_call, selected) = if !erased.is_empty()
        || !receivers.is_empty()
        || has_owner_import
    {
        parse_on_worker(&test.file, observed, move |file, text, allocator| {
            let Ok(expr) = Parser::new(allocator, text, source_type_for(file)).parse_expression()
            else {
                return (true, false, None);
            };
            use oxc_ast_visit::{Visit, walk};
            struct NeedsBinding<'s> {
                receivers: &'s std::collections::BTreeSet<String>,
                erased: &'s std::collections::BTreeSet<String>,
                member: Option<&'s str>,
                found: bool,
            }
            impl<'a> Visit<'a> for NeedsBinding<'_> {
                fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}
                fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
                    self.found |= self.erased.contains(id.name.as_str());
                }
                fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
                    if let Some(access) = call.callee.get_member_expr() {
                        self.found |= matches!(access.object(), Expression::Identifier(id) if self.receivers.contains(id.name.as_str()))
                            || self.member.is_some_and(|owner| access.static_property_name().is_none_or(|name| name == owner));
                    }
                    if !self.found { walk::walk_call_expression(self, call); }
                }
            }
            // Wrapping an unresolved receiver cannot route the suggestion back
            // through the legacy short-name projection.
            let mut needs = NeedsBinding {receivers: &receivers, erased: &referenced,
                member: has_owner_import.then_some(member_name.as_str()), found: false};
            needs.visit_expression(&expr);
            let selected = direct_callable.then(|| selected_repair_call(
                &expr, text, &member_name, &aliases, &receivers,
            )).flatten();
            let plain = selected.as_ref().is_some_and(|call|
                call.bare && call.spelling == member_name
            );
            let mut other_aliases = RepairValueReads {names: &aliases, reads: Vec::new()};
            if plain { other_aliases.visit_expression(&expr); }
            (needs.found || selected.is_some(), !needs.found && plain && other_aliases.reads.is_empty(), selected)
        })
        .unwrap_or((true, false, None))
    } else {
        (false, false, None)
    };
    let stable = || {
        sources
            .and_then(|files| files.get(&owner.file))
            .is_some_and(|source| related_tests::stable_repair_callable(owner, source))
    };
    let named_export =
        || reexport_index.direct_named_callable_export(owner, test, alias_map, workspace_root);
    let valid_import = |import: &TypeScriptImport| {
        test.imports_in_file
            .iter()
            .filter(|other| other.local == import.local)
            .count()
            == 1
            && match import.imported.as_deref() {
                Some("default") => owner.exported_as_default,
                Some(name) if name == owner.name => named_export(),
                _ => false,
            }
    };
    // A sole runtime binding makes every bare use of this spelling the
    // validated import, including an assertion specialized from a table row.
    if plain_owner_call
        && imports
            .iter()
            .any(|import| import.local == owner.name && valid_import(import))
        && stable()
        && !function_replacement::owner_function_replaced_in_file(test, owner, reexport_index)
        && test_source.is_some_and(|source| {
            related_tests::sole_repair_binding(&test.file, source, &owner.name)
        })
    {
        // The only binding of this name in the whole file is the import, so
        // the proof also holds for any other test of the file (the packet's
        // row can be an equal-strength sibling, #11228).
        let mut proof = repair_witness_lines(&owner.name, &owner.name, observed, selected);
        proof.push(format!("typescript_repair_file_binding: {}", owner.name));
        return proof;
    }
    // A value-only oracle (`expect(result)`) has no call to witness. A route
    // that introduces the owner's own name into a new call still needs that
    // name to be the validated import wherever it appears in the file.
    if !needs_binding
        && direct_callable
        && selected.is_none()
        && super::value_hiding_guard::is_plain_identifier(observed)
        && imports
            .iter()
            .any(|import| import.local == owner.name && valid_import(import))
        && stable()
        && !function_replacement::owner_function_replaced_in_file(test, owner, reexport_index)
        && test_source.is_some_and(|source| {
            related_tests::sole_repair_binding(&test.file, source, &owner.name)
        })
    {
        return vec![format!("typescript_repair_file_binding: {}", owner.name)];
    }
    if !needs_binding
        && !imports.iter().any(|import| {
            import.local != owner.name && import.imported.as_deref() == Some(owner.name.as_str())
        })
    {
        if let Some(import) = imports.iter().find(|import| {
            observed
                .strip_prefix(&import.local)
                .is_some_and(|tail| tail.starts_with('('))
        }) && (!stable() || !valid_import(import))
        {
            return vec!["typescript_repair_owner_identity: unresolved".to_owned()];
        }
        return Vec::new();
    }
    let owner_names: std::collections::BTreeSet<String> = imports
        .iter()
        .map(|import| import.local.clone())
        .chain(std::iter::once(owner.name.clone()))
        .chain(namespaces.iter().cloned())
        .collect();
    let selected_span = selected.as_ref().map(|call| call.span);
    let original = observed;
    let observed = observed.to_string();
    // A specialized row or older cache may lack an original source offset.
    // A different call with the same text cannot stand in for that witness.
    let bound = assertion
        .observed_start
        .zip(test_source)
        .and_then(|(start, source)| {
            let end = start.checked_add(u32::try_from(observed.len()).ok()?)?;
            if source.get(start as usize..end as usize)? != observed {
                return None;
            }
            let span = selected_span.unwrap_or(oxc_span::Span::new(0, end - start));
            let offset = start.checked_add(span.start)?;
            let text = span.source_text(&observed).to_string();
            parse_on_worker(&test.file, source, move |file, source, allocator| {
                repair_call_binding(
                    file,
                    source,
                    allocator,
                    (&text, offset),
                    &owner_names,
                    &erased,
                )
            })
            .ok()
            .flatten()
        })
        .and_then(|(local, member)| {
            if enclosing_scope_shadows(test, &local)
                || !stable()
                || function_replacement::owner_function_replaced_in_file(
                    test,
                    owner,
                    reexport_index,
                )
            {
                return None;
            }
            match member {
                Some(member)
                    if member == owner.name && namespaces.contains(&local) && named_export() =>
                {
                    Some(format!("{local}.{member}"))
                }
                None if imports
                    .iter()
                    .any(|import| import.local == local && valid_import(import)) =>
                {
                    Some(local)
                }
                _ => None,
            }
        });
    let Some(bound) = bound else {
        return vec!["typescript_repair_owner_identity: unresolved".to_string()];
    };
    let mut proof = repair_witness_lines(&bound, &owner.name, original, selected);
    if bound == owner.name
        && test_source
            .is_some_and(|source| related_tests::sole_repair_binding(&test.file, source, &bound))
    {
        proof.push(format!("typescript_repair_file_binding: {bound}"));
    }
    proof
}

fn repair_witness_lines(
    bound: &str,
    owner: &str,
    original: &str,
    selected: Option<SelectedRepairCall>,
) -> Vec<String> {
    let mut proof = vec![format!("typescript_repair_witness: {bound} = {original}")];
    if bound != owner {
        proof.push(format!("typescript_repair_callable: {bound}"));
    }
    if let Some(call) = selected.filter(|call| call.projected != original) {
        proof.push(format!(
            "typescript_repair_observed_call: {}",
            call.projected
        ));
    }
    proof
}

struct SelectedRepairCall {
    span: oxc_span::Span,
    spelling: String,
    projected: String,
    candidate: bool,
    bare: bool,
}

/// Select the call whose result the assertion actually reads. Keep its span
/// relative to the original argument so the binding check uses that same AST
/// site in the test file. Multiple possible argument calls are ambiguous.
fn selected_repair_call(
    expression: &Expression<'_>,
    source: &str,
    owner: &str,
    aliases: &std::collections::BTreeSet<String>,
    receivers: &std::collections::BTreeSet<String>,
) -> Option<SelectedRepairCall> {
    use oxc_ast::ast::CallExpression;

    let site = |call: &CallExpression<'_>| {
        let (id, member) = static_repair_callee(call, source)?;
        let local = id.name.as_str();
        let spelling = member.map_or_else(|| local.to_string(), |field| format!("{local}.{field}"));
        let candidate = match member {
            Some(field) => receivers.contains(local) || field == owner,
            None => local == owner || aliases.contains(local),
        };
        let callee = call.callee.span();
        let tail = source.get(callee.end as usize..call.span.end as usize)?;
        Some(SelectedRepairCall {
            span: call.span,
            projected: format!("{spelling}{tail}"),
            spelling,
            candidate,
            bare: member.is_none(),
        })
    };
    let direct_operand = |expr: &Expression<'_>| {
        let Expression::CallExpression(inner) = expr.without_parentheses() else {
            return None;
        };
        site(inner).filter(|call| call.candidate)
    };
    let Expression::CallExpression(outer) = expression.without_parentheses() else {
        let mut selected = match expression.get_inner_expression() {
            Expression::AwaitExpression(value) => direct_operand(&value.argument),
            Expression::UnaryExpression(value) => direct_operand(&value.argument),
            Expression::BinaryExpression(value) => {
                match (direct_operand(&value.left), direct_operand(&value.right)) {
                    (Some(call), None) | (None, Some(call)) => Some(call),
                    _ => None,
                }
            }
            Expression::ArrowFunctionExpression(arrow) => {
                arrow_body_call(arrow).and_then(direct_operand)
            }
            Expression::CallExpression(call) => site(call).filter(|call| call.candidate),
            _ => None,
        }?;
        // The existing output rules own await, thunk, operator and typed-value
        // semantics. Supply identity without rewriting these expressions.
        selected.projected = source.to_owned();
        return Some(selected);
    };
    let outer_site = site(outer)?;
    if outer_site.candidate {
        return Some(outer_site);
    }
    let mut calls = outer.arguments.iter().filter_map(|arg| {
        let Expression::CallExpression(inner) = arg.as_expression()?.without_parentheses() else {
            return None;
        };
        Some(inner)
    });
    if let Some(inner) = calls.next() {
        // A wrapper with two call results does not select either result.
        return if calls.next().is_some() {
            Some(outer_site)
        } else {
            site(inner)
        };
    }
    // A different bare call is also a candidate: its binding must be refused.
    outer_site.bare.then_some(outer_site)
}

/// The one call inside a parameterless arrow, whether `() => call()` or
/// `() => { call(); }` / `() => { return call(); }`.
pub(crate) fn arrow_body_call<'a>(
    arrow: &'a oxc_ast::ast::ArrowFunctionExpression<'a>,
) -> Option<&'a Expression<'a>> {
    if !arrow.params.items.is_empty() {
        return None;
    }
    if arrow.expression {
        return arrow.get_expression();
    }
    let [only] = arrow.body.statements.as_slice() else {
        return None;
    };
    use oxc_ast::ast::Statement;
    match only {
        Statement::ExpressionStatement(statement) => Some(&statement.expression),
        Statement::ReturnStatement(statement) => statement.argument.as_ref(),
        _ => None,
    }
}

/// The syntax admitted for both selection and declaration resolution.
fn static_repair_callee<'a, 'b>(
    call: &'b oxc_ast::ast::CallExpression<'a>,
    source: &str,
) -> Option<(&'b oxc_ast::ast::IdentifierReference<'a>, Option<&'b str>)> {
    if call.optional {
        return None;
    }
    match call.callee.without_parentheses() {
        Expression::Identifier(id) => Some((id.as_ref(), None)),
        Expression::StaticMemberExpression(access)
            if !access.optional && call.type_arguments.is_none() =>
        {
            let Expression::Identifier(id) = &access.object else {
                return None;
            };
            let member = access.property.name.as_str();
            (access.span.source_text(source) == format!("{}.{member}", id.name))
                .then_some((id.as_ref(), Some(member)))
        }
        _ => None,
    }
}

struct RepairValueReads<'s> {
    names: &'s std::collections::BTreeSet<String>,
    reads: Vec<(String, oxc_span::Span)>,
}
impl<'a> oxc_ast_visit::Visit<'a> for RepairValueReads<'_> {
    fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        if self.names.contains(id.name.as_str()) {
            self.reads.push((id.name.to_string(), id.span));
        }
    }
}

/// Locate the observed call in the parsed registration body. The parser
/// decides which side of a declaration or expression a binding belongs to.
fn repair_call_binding(
    file: &Path,
    source: &str,
    allocator: &Allocator,
    observed: (&str, u32),
    owner_names: &std::collections::BTreeSet<String>,
    erased: &std::collections::BTreeSet<String>,
) -> Option<(String, Option<String>)> {
    use oxc_ast::ast::{BindingIdentifier, CallExpression};
    use oxc_ast_visit::{Visit, walk};
    use oxc_span::Span;

    struct CallTarget {
        local: String,
        member: Option<String>,
    }

    /// One observed call: its bound name, its span and its argument reads.
    type CallMatch = (CallTarget, Span, Vec<(String, Span)>);

    struct Calls<'s> {
        source: &'s str,
        observed: (&'s str, u32),
        matches: Vec<CallMatch>,
        erased: &'s std::collections::BTreeSet<String>,
        owner_names: &'s std::collections::BTreeSet<String>,
    }
    impl<'a> Visit<'a> for Calls<'_> {
        fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
            let binding = static_repair_callee(call, self.source);
            if let Some((id, member)) = binding
                && call.span.start == self.observed.1
                && call.span.source_text(self.source) == self.observed.0
            {
                let mut reads = RepairValueReads {
                    names: self.owner_names,
                    reads: Vec::new(),
                };
                reads.visit_call_expression(call);
                if matches!(reads.reads.as_slice(), [(_, span)] if *span == id.span) {
                    let mut arguments = RepairValueReads {
                        names: self.erased,
                        reads: Vec::new(),
                    };
                    arguments.visit_call_expression(call);
                    let target = CallTarget {
                        local: id.name.to_string(),
                        member: member.map(str::to_owned),
                    };
                    self.matches.push((target, id.span, arguments.reads));
                }
            }
            walk::walk_call_expression(self, call);
        }
    }

    // OXC supplies the lexical scope boundaries, including loops, catch
    // parameters and functions. On exit only the call propagates to its
    // ancestors. A sibling scope never contributes its lexical bindings.
    #[derive(Default)]
    struct Scope {
        var_scope: bool,
        has_binding: bool,
        initialized_local: bool,
        has_read: bool,
    }
    struct Bindings<'s> {
        name: &'s str,
        read: Span,
        scopes: Vec<Scope>,
        resolved: Option<bool>,
    }
    impl<'a> Visit<'a> for Bindings<'_> {
        // Import provenance is checked against the resolved module and export.
        // Other declarations still shadow the selected reference normally.
        fn visit_import_declaration(&mut self, _: &oxc_ast::ast::ImportDeclaration<'a>) {}
        // Only value-space declarations can shadow the runtime callable.
        // OXC classifies interfaces and type aliases separately from enums,
        // namespaces, classes and functions, which can all bind a value.
        fn visit_declaration(&mut self, decl: &Declaration<'a>) {
            if !decl.is_type() {
                walk::walk_declaration(self, decl);
            }
        }
        fn visit_ts_type(&mut self, _: &oxc_ast::ast::TSType<'a>) {}
        fn visit_ts_type_parameter_declaration(
            &mut self,
            _: &oxc_ast::ast::TSTypeParameterDeclaration<'a>,
        ) {
        }
        fn enter_scope(
            &mut self,
            flags: oxc_syntax::scope::ScopeFlags,
            _: &std::cell::Cell<Option<oxc_syntax::scope::ScopeId>>,
        ) {
            self.scopes.push(Scope {
                var_scope: flags.is_var(),
                ..Scope::default()
            });
        }
        fn leave_scope(&mut self) {
            if let Some(scope) = self.scopes.pop() {
                if scope.has_read && scope.has_binding {
                    self.resolved = Some(scope.initialized_local);
                }
                if let Some(parent) = self.scopes.last_mut() {
                    parent.has_read |= scope.has_read && !scope.has_binding;
                }
            }
        }
        fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
            if id.span == self.read
                && let Some(scope) = self.scopes.last_mut()
            {
                scope.has_read = true;
            }
        }
        fn visit_variable_declaration(&mut self, decl: &oxc_ast::ast::VariableDeclaration<'a>) {
            if decl.declare {
                for declarator in &decl.declarations {
                    self.visit_binding_pattern(&declarator.id);
                }
            } else {
                walk::walk_variable_declaration(self, decl);
            }
        }
        fn visit_variable_declarator(&mut self, decl: &VariableDeclarator<'a>) {
            // Only accept an erased-name argument when its nearest lexical
            // binding is a concrete local initialized before this read.
            if !decl.kind.is_var()
                && decl.init.is_some()
                && decl.span.end <= self.read.start
                && let oxc_ast::ast::BindingPattern::BindingIdentifier(id) = &decl.id
                && id.name == self.name
                && let Some(scope) = self.scopes.last_mut()
            {
                scope.initialized_local = true;
            }
            if decl.kind.is_var()
                && decl
                    .id
                    .get_binding_identifiers()
                    .iter()
                    .any(|id| id.name == self.name)
                && let Some(scope) = self.scopes.iter_mut().rev().find(|scope| scope.var_scope)
            {
                scope.has_binding = true;
            }
            walk::walk_variable_declarator(self, decl);
        }
        fn visit_function(
            &mut self,
            function: &Function<'a>,
            flags: oxc_syntax::scope::ScopeFlags,
        ) {
            // OXC visits the function's id inside its own scope. A declaration
            // also binds that name in the surrounding scope.
            if function.is_declaration()
                && let Some(id) = &function.id
            {
                self.visit_binding_identifier(id);
            }
            walk::walk_function(self, function, flags);
        }
        fn visit_expression(&mut self, expr: &Expression<'a>) {
            // A class expression's private id is visited before its class
            // scope opens. It can only bind a call within the expression.
            if matches!(expr, Expression::ClassExpression(_))
                && !expr.span().contains_inclusive(self.read)
            {
                return;
            }
            walk::walk_expression(self, expr);
        }
        fn visit_binding_identifier(&mut self, id: &BindingIdentifier<'a>) {
            if id.name == self.name
                && let Some(scope) = self.scopes.last_mut()
            {
                scope.has_binding = true;
            }
        }
    }
    let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
    if !parsed.errors.is_empty() {
        return None;
    }
    let mut calls = Calls {
        source,
        observed,
        matches: Vec::new(),
        owner_names,
        erased,
    };
    calls.visit_program(&parsed.program);
    let [(target, read, arguments)] = calls.matches.as_slice() else {
        return None;
    };
    let resolve = |name: &str, read: Span| {
        let mut bindings = Bindings {
            name,
            read,
            scopes: Vec::new(),
            resolved: None,
        };
        bindings.visit_program(&parsed.program);
        bindings.resolved
    };
    (resolve(&target.local, *read).is_none()
        && arguments
            .iter()
            .all(|(arg, read)| resolve(arg, *read) == Some(true)))
    .then(|| (target.local.clone(), target.member.clone()))
}

/// Extra refusal evidence for identities the output layer cannot infer from
/// spelling. Read only the selected oracle's own test and relation rules.
fn selected_calls_nested_owner(
    observed: &str,
    test: &TypeScriptTest,
    owner: &TypeScriptOwner,
    index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    root: Option<&Path>,
) -> bool {
    if let Some(receivers) = method_call_receivers(test, owner, alias_map, root) {
        return nested_owner_call(
            observed,
            NestedOwnerIdentity::Method {
                name: &owner.name,
                receivers: &receivers,
            },
        )
        .ok()
        .flatten()
        .is_some();
    }
    let mut names = named_import_owner_locals(test, owner, alias_map, root);
    names.extend(reexport_owner_call_locals(
        test, owner, index, alias_map, root,
    ));
    names.sort_unstable();
    names.dedup();
    names.len() > 1
        && nested_owner_call(observed, NestedOwnerIdentity::Selected(&names))
            .ok()
            .flatten()
            .is_some()
}

/// Pick the highest-rank assertion from a test body. Used to summarise a
/// related test's strongest oracle for the classifier.
pub(crate) fn strongest_assertion(
    assertions: &[TypeScriptAssertion],
) -> Option<&TypeScriptAssertion> {
    assertions
        .iter()
        .max_by_key(|assertion| assertion.oracle_strength.rank())
}

pub(crate) fn related_mock_payload_oracle(related: &[RelatedTest]) -> Option<String> {
    related.iter().find_map(|test| {
        (test.oracle_kind == OracleKind::MockExpectation)
            .then_some(test.oracle.as_deref())
            .flatten()
            .filter(|oracle| !oracle.contains("..."))
            .map(str::to_string)
    })
}

/// Collect the deduplicated set of module paths that any related test
/// file mocks via syntactic `vi.mock("path")` / `jest.mock("path")`.
///
/// Related tests are identified through the same fallback ordering as
/// `find_related_tests`: trusted call/import relations first, then
/// uncertainty-only name/proximity links only when no trusted relation exists.
/// Each selected test contributes its file-local mock registrations. The
/// classifier uses the resulting list to surface the `mocked_module`
/// static-limit per RIPR-SPEC-0026.
///
/// `workspace_root`, `reexport_index`, and `alias_map` MUST be the same
/// values the classifier passed to `related_test_candidates` for the credited
/// relation set: the mock producer set must be identical to that set, so a
/// cross-package test the relation layer excluded (or an alias the relation
/// layer resolved differently) cannot re-enter through the mock collector
/// and force a wrong actionable `mocked_module` signal on the finding. The
/// `relation_index` MUST likewise be the same pre-filter, so the collector
/// sees exactly the candidates pass 1 admitted (#10028).
#[cfg(test)]
pub(crate) fn collect_related_mock_paths(
    owner: &TypeScriptOwner,
    all_tests: &[TypeScriptTest],
    workspace_root: Option<&Path>,
    reexport_index: &ReExportIndex,
    alias_map: Option<&TsAliasMap>,
    relation_index: &RelationIndex,
) -> Vec<String> {
    mock_paths_from_candidates(&related_test_candidates(
        owner,
        all_tests,
        workspace_root,
        reexport_index,
        alias_map,
        relation_index,
    ))
}

/// The mock-path projection of an already computed candidate list: each
/// candidate's `mocks_in_file` contributed once, in candidate order. Callers
/// that hold the owner's candidates (`owner_line_context`) project them
/// instead of recomputing the whole relation scan, which is deterministic for
/// the same inputs.
pub(crate) fn mock_paths_from_candidates(
    candidates: &[TypeScriptRelatedCandidate<'_>],
) -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for candidate in candidates {
        // An inherited mock already filtered substituted routes during relation
        // resolution. Its registration alone says nothing about this owner;
        // `offpath_mocks::add_inherited_owner_mocks` adds those that do.
        let mocks = &candidate.test.mocks_in_file;
        for mock in mocks.iter().take(candidate.local_mock_count) {
            let path = mock.specifier();
            if !paths.iter().any(|existing| existing == path) {
                paths.push(path.to_string());
            }
        }
    }
    paths
}

/// `text` as a JavaScript double-quoted string literal. Rust's `{:?}` is not
/// JavaScript escaping (`\u{..}`, `\0`), so the escapes are written out.
fn js_double_quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') => {
                let mut units = [0u16; 2];
                for unit in c.encode_utf16(&mut units) {
                    out.push_str(&format!("\\u{unit:04x}"));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) mod throws_advice;
mod throws_payload;

#[cfg(test)]
mod js_literal_tests;
