//! Runner-aware next step for a broad error oracle (#17576).
//!
//! A `broad_error` reading tells the user to pin the thrown error. The form
//! that pins it belongs to the runner whose assertion the related test uses:
//! Jest/Vitest `toThrow`, `node:assert` `throws` / `rejects`, or AVA
//! `t.throws` / `t.throwsAsync`. Naming Jest's `toThrow` in an AVA or
//! `node:test` suite points at an API the suite does not use.

use super::*;

/// The error-assertion family the related tests use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ThrowsAdviceForm {
    /// Jest / Vitest `expect(...)` error matchers (`toThrow`, `rejects`).
    Jest,
    /// `node:assert` `throws` / `rejects`, imported or `t.assert` (node:test).
    NodeAssert,
    /// AVA `t.throws` / `t.throwsAsync`.
    Ava,
    /// Any other error assertion, or related tests that mix families.
    Other,
}

/// The family of one error assertion, or `None` for a non-error assertion.
fn assertion_form(
    test: &TypeScriptTest,
    assertion: &TypeScriptAssertion,
) -> Option<ThrowsAdviceForm> {
    if !matches!(
        assertion.oracle_kind,
        OracleKind::BroadError | OracleKind::ExactErrorVariant
    ) {
        return None;
    }
    let imports = |module: &str| {
        test.imports_in_file
            .iter()
            .any(|import| import.source == module)
    };
    let rendered = assertion.rendered_call.as_deref();
    Some(match (assertion.matcher.as_str(), rendered) {
        // `expect(...)` matchers: `toThrow`, and a promoted rejection
        // equality (`expect(...).rejects.toBe("x")`).
        (matcher, None) if matcher.starts_with("to") => ThrowsAdviceForm::Jest,
        (matcher, Some(rendered))
            if matcher.starts_with("to") && rendered_call_is_jest_rejection(rendered) =>
        {
            ThrowsAdviceForm::Jest
        }
        ("throws" | "throwsAsync", Some(rendered))
            if imports("ava")
                && rendered
                    .split('(')
                    .next()
                    .is_some_and(|callee| callee.matches('.').count() == 1) =>
        {
            ThrowsAdviceForm::Ava
        }
        ("throws" | "rejects", Some(rendered))
            if rendered.contains(".assert.") || rendered.contains("[\"assert\"].") =>
        {
            ThrowsAdviceForm::NodeAssert
        }
        ("throws" | "rejects", Some(_))
            if !imports("chai") && NODE_ASSERT_MODULES.iter().any(|module| imports(module)) =>
        {
            ThrowsAdviceForm::NodeAssert
        }
        _ => ThrowsAdviceForm::Other,
    })
}

fn runner_form_from_imports(tests: &[&TypeScriptTest]) -> ThrowsAdviceForm {
    let mut ava = false;
    let mut node = false;
    let mut jest = false;
    for test in tests {
        for import in &test.imports_in_file {
            match import.source.as_str() {
                "ava" => ava = true,
                "vitest" | "@jest/globals" => jest = true,
                "node:test" => node = true,
                source if NODE_ASSERT_MODULES.contains(&source) => node = true,
                _ => {}
            }
        }
    }
    let kinds = u8::from(ava) + u8::from(node) + u8::from(jest);
    match kinds {
        0 => ThrowsAdviceForm::Jest,
        1 if ava => ThrowsAdviceForm::Ava,
        1 if node => ThrowsAdviceForm::NodeAssert,
        1 => ThrowsAdviceForm::Jest,
        _ => ThrowsAdviceForm::Other,
    }
}

/// The one family every related error assertion shares. When the related tests
/// hold no error assertion, fall back to the runner those files import (#21337).
pub(crate) fn throws_advice_form<'a>(
    tests: impl IntoIterator<Item = &'a TypeScriptTest>,
) -> ThrowsAdviceForm {
    let tests: Vec<_> = tests.into_iter().collect();
    let mut found = None;
    for test in &tests {
        for form in test
            .assertions
            .iter()
            .filter_map(|assertion| assertion_form(test, assertion))
        {
            match found {
                None => found = Some(form),
                Some(seen) if seen == form => {}
                Some(_) => return ThrowsAdviceForm::Other,
            }
        }
    }
    found.unwrap_or_else(|| runner_form_from_imports(&tests))
}

/// Next step when the payload pins the change but its callback runs another
/// function (#19535).
pub(crate) fn payload_callback_mismatch_recommendation(
    owner_name: &str,
    form: ThrowsAdviceForm,
    discriminator: &str,
) -> String {
    let call_owner = match form {
        ThrowsAdviceForm::Jest => {
            format!(
                "assert the thrown error of a call of `{owner_name}` with `expect(() => {owner_name}(...)).toThrow(...)`"
            )
        }
        ThrowsAdviceForm::NodeAssert => format!(
            "assert the thrown error of a call of `{owner_name}` in the `assert.throws` / `assert.rejects` callback"
        ),
        ThrowsAdviceForm::Ava => format!(
            "assert the thrown error of a call of `{owner_name}` in the `t.throws` / `t.throwsAsync` callback"
        ),
        ThrowsAdviceForm::Other => {
            format!(
                "assert the thrown error of a call of `{owner_name}` in the related error assertion"
            )
        }
    };
    format!(
        "TypeScript preview advisory: the error assertion's callback does not call the edited function `{owner_name}`, so broad error evidence does not establish the missing check `{discriminator}`; {call_owner} and no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
    )
}

/// The next step for a `broad_error` oracle, in the runner's own form.
pub(crate) fn broad_error_recommendation(form: ThrowsAdviceForm, discriminator: &str) -> String {
    let pin = match form {
        ThrowsAdviceForm::Jest => {
            return weak_oracle_recommendation(&OracleKind::BroadError, discriminator, None);
        }
        ThrowsAdviceForm::NodeAssert => {
            "pass the exact expected error as the second argument of `assert.throws` / `assert.rejects` (an object such as `{ name, message }` with literal values, or a built-in error such as `new TypeError('<message>')`)"
        }
        ThrowsAdviceForm::Ava => {
            "give `t.throws` / `t.throwsAsync` an expectation object with the exact `message` literal (optionally with `instanceOf`)"
        }
        ThrowsAdviceForm::Other => {
            "pin the exact thrown error (its message, or its class and message) in the related error assertion"
        }
    };
    format!(
        "TypeScript preview advisory: broad error evidence does not establish the missing check `{discriminator}`; {pin} and no actionable repair packet is emitted until verify, receipt, and edit-boundary fields are available."
    )
}

/// A handler can turn a throw or an awaited rejection into a normal result.
/// This only selects wording. An unreadable owner gets conditional advice.
pub(crate) fn may_handle_failure(owner: &TypeScriptOwner, line: usize) -> bool {
    let Some(source) = owner.source_text.as_deref() else {
        return true;
    };
    if !source.contains("try") && !source.contains("catch") && !source.contains("then") {
        return false;
    }
    let Some(index) = line.checked_sub(owner.source_start_line()) else {
        return true;
    };
    let wrapped;
    let source = if owner.owner_kind == OwnerKind::Method {
        wrapped = format!("class Owner {{ {source} }}");
        &wrapped
    } else {
        source
    };
    parse_on_worker(&owner.file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() || index >= source.lines().count() {
            return true;
        }
        let mut handlers = ErrorHandlers {
            source: SourceText::new(source),
            line: index + 1,
            caught: false,
            returned_rejection: false,
            replaced: false,
            protected_await: false,
            scopes: Vec::new(),
        };
        oxc_ast_visit::Visit::visit_program(&mut handlers, &parsed.program);
        handlers.replaced || (handlers.caught && !handlers.returned_rejection)
    })
    .unwrap_or(true)
}

struct ErrorHandlers<'s> {
    source: SourceText<'s>,
    line: usize,
    caught: bool,
    returned_rejection: bool,
    replaced: bool,
    protected_await: bool,
    scopes: Vec<ReceiverScope<'s>>,
}

struct ReceiverScope<'s> {
    // An untracked binding still shadows an outer promise of the same name.
    locals: std::collections::HashMap<&'s str, bool>,
    outer_await: Option<bool>,
}

impl ErrorHandlers<'_> {
    fn covers(&self, span: oxc_span::Span) -> bool {
        self.source.line_for_offset(span.start as usize) <= self.line
            && self.line <= self.source.line_for_offset(span.end as usize)
    }

    fn receives_change(&self, expr: &Expression<'_>) -> bool {
        if self.covers(expr.span()) {
            return true;
        }
        // A rejection can pass through a chain such as p.then(ok).catch(f).
        // Follow the receivers only, never a callback argument.
        let mut receiver = expr.get_inner_expression();
        while let Expression::CallExpression(step) = receiver
            && let Some(member) = step.callee.get_inner_expression().as_member_expression()
            && matches!(
                member.static_property_name(),
                Some("then" | "catch" | "finally")
            )
        {
            receiver = member.object().get_inner_expression();
        }
        matches!(receiver, Expression::Identifier(id)
            if self.scopes.iter().rev().find_map(|s| s.locals.get(id.name.as_str())) == Some(&true))
    }

    fn assign(&mut self, name: &str, changed: bool) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(value) = scope.locals.get_mut(name) {
                *value = changed;
                break;
            }
            if scope.outer_await.is_some() {
                break;
            }
        }
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for ErrorHandlers<'a> {
    fn enter_scope(
        &mut self,
        flags: oxc_syntax::scope::ScopeFlags,
        _: &std::cell::Cell<Option<oxc_syntax::scope::ScopeId>>,
    ) {
        // A nested function's awaits and writes run separately from its caller.
        self.scopes.push(ReceiverScope {
            locals: Default::default(),
            outer_await: flags
                .is_function()
                .then(|| std::mem::take(&mut self.protected_await)),
        });
    }

    fn leave_scope(&mut self) {
        if let Some(outer) = self.scopes.pop().and_then(|scope| scope.outer_await) {
            self.protected_await = outer;
        }
    }

    fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.locals.insert(id.name.as_str(), false);
        }
    }

    fn visit_variable_declarator(&mut self, decl: &VariableDeclarator<'a>) {
        oxc_ast_visit::walk::walk_variable_declarator(self, decl);
        if let BindingPattern::BindingIdentifier(id) = &decl.id
            && let Some(init) = &decl.init
        {
            self.assign(id.name.as_str(), self.receives_change(init));
        }
    }

    fn visit_assignment_expression(&mut self, expr: &oxc_ast::ast::AssignmentExpression<'a>) {
        oxc_ast_visit::walk::walk_assignment_expression(self, expr);
        if let oxc_ast::ast::AssignmentTarget::AssignmentTargetIdentifier(id) = &expr.left {
            self.assign(
                id.name.as_str(),
                expr.operator.is_assign() && self.receives_change(&expr.right),
            );
        }
    }

    fn visit_await_expression(&mut self, expr: &oxc_ast::ast::AwaitExpression<'a>) {
        // A promise created earlier can reject at this protected await.
        self.replaced |= self.protected_await && self.receives_change(&expr.argument);
        oxc_ast_visit::walk::walk_await_expression(self, expr);
    }

    fn visit_call_expression(&mut self, call: &oxc_ast::ast::CallExpression<'a>) {
        // A rejection handler can replace its receiver's failure. A throw
        // inside the handler itself rejects the *next* promise instead.
        if let Some(member) = call.callee.get_inner_expression().as_member_expression()
            && match member.static_property_name() {
                Some("catch") => !call.arguments.is_empty(),
                Some("then") => call.arguments.len() >= 2,
                _ => false,
            }
        {
            self.replaced |= self.receives_change(member.object());
        }
        oxc_ast_visit::walk::walk_call_expression(self, call);
    }

    fn visit_try_statement(&mut self, stmt: &oxc_ast::ast::TryStatement<'a>) {
        let in_body = self.covers(stmt.block.span);
        let catches = stmt
            .handler
            .as_ref()
            .is_some_and(|h| !catch_only_rethrows_caught_error(h));
        let replaces = stmt
            .finalizer
            .as_ref()
            .is_some_and(|f| finalizer_can_replace_completion(&f.body));
        self.caught |= in_body && catches;
        self.replaced |=
            replaces && (in_body || stmt.handler.as_ref().is_some_and(|h| self.covers(h.span)));

        let outer = self.protected_await;
        self.protected_await = outer || catches || replaces;
        self.visit_block_statement(&stmt.block);
        if let Some(handler) = &stmt.handler {
            self.protected_await = outer || replaces;
            self.visit_catch_clause(handler);
        }
        self.protected_await = outer;
        if let Some(finalizer) = &stmt.finalizer {
            self.visit_block_statement(finalizer);
        }
    }

    fn visit_return_statement(&mut self, stmt: &oxc_ast::ast::ReturnStatement<'a>) {
        // A returned rejection bypasses the local catch. Awaiting it does not.
        self.returned_rejection |= self.covers(stmt.span)
            && stmt.argument.as_ref().is_some_and(|arg| {
                matches!(arg.get_inner_expression(), Expression::CallExpression(call)
                    if call.callee.is_specific_member_access("Promise", "reject"))
            });
        oxc_ast_visit::walk::walk_return_statement(self, stmt);
    }
}

/// Stage summary when no strong discriminator is tied on an error-path edit.
pub(crate) fn error_path_discriminate_summary(
    runner: ThrowsAdviceForm,
    failure_may_be_handled: bool,
) -> String {
    if failure_may_be_handled {
        return "TypeScript preview adapter found no strong discriminator; exercise the changed line and pin what the caller actually receives (a return value, rejection, or propagated error) instead of an exact-value equality check (`toBe` / `toEqual` / `toStrictEqual`).".to_string();
    }
    let runner_hint = match runner {
        ThrowsAdviceForm::NodeAssert => "`assert.throws` / `assert.rejects`",
        ThrowsAdviceForm::Ava => "`t.throws` / `t.throwsAsync`",
        ThrowsAdviceForm::Jest => "`toThrow` / awaited `rejects`",
        ThrowsAdviceForm::Other => "a runner-appropriate error assertion",
    };
    format!(
        "TypeScript preview adapter found no strong discriminator; exercise the changed error path and pin the thrown or rejected error with {runner_hint} instead of an exact-value equality check (`toBe` / `toEqual` / `toStrictEqual`)."
    )
}

/// Missing-evidence line for a weak error-path row with no tied assertion.
pub(crate) fn error_path_missing_summary(owner_name: &str, failure_may_be_handled: bool) -> String {
    if failure_may_be_handled {
        return format!(
            "Related test reaches `{owner_name}` without a tied observation of what the caller receives when the changed line runs; assert the return value, rejection, or error that reaches the caller rather than only a smoke truthiness check."
        );
    }
    format!(
        "Related test reaches `{owner_name}` without a tied error assertion on the changed throw or rejection; add a runner-appropriate throw/reject check rather than an exact-value equality assertion."
    )
}

/// The next step for a changed error path with no named missing check.
pub(crate) fn error_path_recommendation(
    owner: &TypeScriptOwner,
    line: usize,
    runner: ThrowsAdviceForm,
    related_checks_error: bool,
) -> String {
    let review = if related_checks_error {
        "a related test checks for an error, but ripr cannot tie it to this line. First check by hand whether that test already notices this change. If needed, "
    } else {
        ""
    };
    let (instruction, runner) = if may_handle_failure(owner, line) {
        (
            "trace what reaches the caller when the changed line runs. If the error is handled internally, check the exact return value or another observable effect. If nothing differs, review the input before adding a test. If an error escapes, compare its full message, code or constructor for equality.",
            "",
        )
    } else {
        let form = match runner {
            ThrowsAdviceForm::NodeAssert => {
                " Use a validation function with `assert.throws` or awaited `assert.rejects`."
            }
            ThrowsAdviceForm::Ava => {
                " Inspect the error returned by `t.throws` or awaited `t.throwsAsync`; for a primitive string rejection use `{ any: true }` and compare the reason or message for equality."
            }
            ThrowsAdviceForm::Other => " Use the related test's assertion library.",
            ThrowsAdviceForm::Jest => {
                " In Jest or Vitest, `toThrow('<message>')` matches a substring. Await `rejects` for a promise."
            }
        };
        (
            "exercise the changed line with a test that asserts the exact error the caller receives. Compare the full message, code or constructor for equality, whichever changed. For a primitive, compare the value itself.",
            form,
        )
    };
    format!(
        "TypeScript preview advisory: {review}{instruction}{runner} Verify the check passes on the new version and fails on the old version. No actionable repair packet is emitted until the target shape is explicit."
    )
}
