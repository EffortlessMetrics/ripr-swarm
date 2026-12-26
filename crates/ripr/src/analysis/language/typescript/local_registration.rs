//! A call of a local Vitest suite factory can identify the imported function
//! exercised by its generated tests even when their titles and rows are dynamic.

use super::*;
use oxc_ast::ast::{Argument, CallExpression, Declaration, Function, Program, PropertyKind};
use oxc_ast_visit::{Visit, walk};
use std::collections::BTreeMap;

#[derive(Default)]
struct Uses {
    bindings: usize,
    references: usize,
    direct_calls: usize,
    table_normalization_uses: usize,
}

#[derive(Default)]
struct Identities(BTreeMap<String, Uses>);

impl<'a> Visit<'a> for Identities {
    fn visit_binding_identifier(&mut self, id: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.0.entry(id.name.to_string()).or_default().bindings += 1;
    }
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        self.0.entry(id.name.to_string()).or_default().references += 1;
    }
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if !call.optional
            && let Expression::Identifier(id) = call.callee.get_inner_expression()
        {
            self.0.entry(id.name.to_string()).or_default().direct_calls += 1;
        }
        if let [Argument::Identifier(arg)] = call.arguments.as_slice()
            && (call.callee.is_specific_member_access("Array", "isArray")
                || call.callee.is_specific_member_access("Object", "entries"))
        {
            self.0
                .entry(arg.name.to_string())
                .or_default()
                .table_normalization_uses += 1;
        }
        walk::walk_call_expression(self, call);
    }
    fn visit_assignment_expression(&mut self, assignment: &oxc_ast::ast::AssignmentExpression<'a>) {
        use oxc_ast::ast::AssignmentTarget;
        use oxc_syntax::operator::AssignmentOperator;
        if let AssignmentTarget::AssignmentTargetIdentifier(id) = &assignment.left
            && assignment.operator == AssignmentOperator::Assign
            && let Expression::CallExpression(map) = assignment.right.get_inner_expression()
            && !map.optional
            && let Expression::StaticMemberExpression(method) = &map.callee
            && method.property.name == "map"
            && let Expression::CallExpression(entries) = &method.object
            && entries
                .callee
                .is_specific_member_access("Object", "entries")
            && matches!(entries.arguments.as_slice(), [Argument::Identifier(arg)] if arg.name == id.name)
        {
            self.0
                .entry(id.name.to_string())
                .or_default()
                .table_normalization_uses += 1;
        }
        walk::walk_assignment_expression(self, assignment);
    }
}

fn local_function<'a>(stmt: &'a Statement<'a>) -> Option<&'a Function<'a>> {
    match stmt {
        Statement::FunctionDeclaration(function) => Some(function),
        Statement::ExportNamedDeclaration(export) => match &export.declaration {
            Some(Declaration::FunctionDeclaration(function)) => Some(function),
            _ => None,
        },
        _ => None,
    }
}

// These statements can configure a table before registration. Do not walk
// past a return, throw, unrelated loop or another control transfer.
fn setup(stmt: &Statement<'_>) -> bool {
    match stmt {
        Statement::VariableDeclaration(_) => true,
        Statement::ExpressionStatement(expr) => {
            matches!(expr.expression, Expression::AssignmentExpression(_))
        }
        Statement::BlockStatement(block) => block.body.iter().all(setup),
        Statement::IfStatement(branch) => {
            setup(&branch.consequent) && branch.alternate.as_ref().is_none_or(setup)
        }
        _ => false,
    }
}

/// `table` is a literal that holds an entry whatever its other parts turn
/// out to be: an array with an element written out, or an object with a
/// plain property. A spread or a computed key can add entries or replace
/// one, never remove the one that is written. A hole is a row of its own
/// whose value is `undefined`: reading a position of it throws while the
/// file is collected, so an array with a hole is no table.
fn has_a_row(table: &Expression<'_>) -> bool {
    match runtime_expression(table) {
        Expression::ArrayExpression(array) => {
            array
                .elements
                .iter()
                .any(|element| element.as_expression().is_some())
                && !array.elements.iter().any(|element| {
                    matches!(element, oxc_ast::ast::ArrayExpressionElement::Elision(_))
                })
        }
        Expression::ObjectExpression(object) => object.properties.iter().any(|property| {
            let ObjectPropertyKind::ObjectProperty(property) = property else {
                return false;
            };
            let key = match &property.key {
                PropertyKey::StaticIdentifier(identifier) => identifier.name.as_str(),
                PropertyKey::StringLiteral(literal) => literal.value.as_str(),
                // `{ 1: 3 }` has the own key "1".
                PropertyKey::NumericLiteral(_) => "",
                _ => return false,
            };
            !property.computed && property.kind == PropertyKind::Init && key != "__proto__"
        }),
        _ => false,
    }
}

fn bare_call<'a>(stmt: &'a Statement<'a>) -> Option<(&'a str, &'a CallExpression<'a>)> {
    let call = statement_call(stmt)?;
    let Expression::Identifier(id) = &call.callee else {
        return None;
    };
    (!call.optional).then_some((id.name.as_str(), call))
}

// Follow only evaluation of a call, its ordinary arguments and its receiver.
// Branches, optional chains, lazy callbacks and method names supply no call.
fn evaluates(expression: &Expression<'_>, name: &str) -> bool {
    match expression.get_inner_expression() {
        Expression::CallExpression(call) if !call.optional => {
            matches!(call.callee.get_inner_expression(), Expression::Identifier(id) if id.name == name)
                || evaluates(&call.callee, name)
                || call
                    .arguments
                    .iter()
                    .filter_map(Argument::as_expression)
                    .any(|arg| evaluates(arg, name))
        }
        Expression::StaticMemberExpression(member) if !member.optional => {
            evaluates(&member.object, name)
        }
        _ => false,
    }
}

fn plain_callback(call: &CallExpression<'_>) -> bool {
    match call.arguments.get(1) {
        Some(Argument::ArrowFunctionExpression(arrow)) => {
            !arrow.r#async && arrow.params.items.is_empty() && arrow.params.rest.is_none()
        }
        Some(Argument::FunctionExpression(function)) => {
            !function.r#async
                && !function.generator
                && function.params.items.is_empty()
                && function.params.rest.is_none()
        }
        _ => false,
    }
}

fn callback_calls(call: &CallExpression<'_>, param: &str) -> bool {
    let Some(body) = call
        .arguments
        .get(1)
        .and_then(function_body_statements_from_argument)
    else {
        return false;
    };
    for (at, stmt) in body.iter().enumerate() {
        match stmt {
            Statement::ExpressionStatement(statement)
                if evaluates(&statement.expression, param) =>
            {
                return true;
            }
            // #19527: `const r = fn(...args); expect(r)...` evaluates the
            // parameter in the initializer. The assertion comes later, so
            // the rest of the callback must be straight-line: an `if`
            // around `expect(r)` would be read as an assertion that runs.
            Statement::VariableDeclaration(local)
                if local.declarations.iter().any(|declared| {
                    declared
                        .init
                        .as_ref()
                        .is_some_and(|init| evaluates(init, param))
                }) =>
            {
                return body[at + 1..].iter().all(|later| {
                    matches!(
                        later,
                        Statement::ExpressionStatement(_) | Statement::VariableDeclaration(_)
                    )
                });
            }
            Statement::ExpressionStatement(_) | Statement::VariableDeclaration(_) => {}
            _ => break,
        }
    }
    false
}

struct Suite<'a> {
    name: &'a str,
    params: Vec<&'a str>,
    table_slot: usize,
    /// `for (const row of T)` / `for (let row of T)`: each pass has its own
    /// row, so a callback sees the row it was registered for.
    row_per_pass: bool,
    /// The loop header's binding when it takes each row apart
    /// (`for (const [input, expected] of T)`); `None` for a plain name.
    row_pattern: Option<&'a oxc_ast::ast::BindingPattern<'a>>,
    guard: String,
    registrations: &'a [Statement<'a>],
    /// Statements of the function body ahead of its `describe(...)`.
    prelude: &'a [Statement<'a>],
    /// Statements of the suite callback ahead of its loop.
    suite_prelude: &'a [Statement<'a>],
}

impl<'a> Suite<'a> {
    fn from_function(function: &'a Function<'a>, source: &SourceText<'_>) -> Option<Self> {
        let name = function.id.as_ref()?.name.as_str();
        if function.generator || function.r#async || function.params.rest.is_some() {
            return None;
        }
        let (suite, before) = function.body.as_ref()?.statements.split_last()?;
        let prelude = before;
        let ("describe", describe) = bare_call(suite)? else {
            return None;
        };
        if !before.iter().all(setup) || describe.arguments.len() != 2 || !plain_callback(describe) {
            return None;
        }
        let (_, suite_body) = describe_body_from_statement(suite, source, None)?;
        let (loop_stmt, before) = suite_body.split_last()?;
        let Statement::ForOfStatement(for_of) = loop_stmt else {
            return None;
        };
        let Expression::Identifier(rows) = for_of.right.get_inner_expression() else {
            return None;
        };
        if !before.iter().all(setup) {
            return None;
        }
        let suite_prelude = before;
        let (guard, _, registrations) = unprovable_loop_body(loop_stmt, source)?;
        let params = function
            .params
            .items
            .iter()
            .map(|parameter| {
                if parameter.initializer.is_some() {
                    return None;
                }
                owners::binding_identifier_name(&parameter.pattern)
            })
            .collect::<Option<Vec<_>>>()?;
        let table_slot = params.iter().position(|p| *p == rows.name)?;
        Some(Self {
            name,
            params,
            table_slot,
            guard,
            registrations,
            prelude,
            suite_prelude,
            row_pattern: match &for_of.left {
                oxc_ast::ast::ForStatementLeft::VariableDeclaration(row) => row
                    .declarations
                    .first()
                    .map(|declarator| &declarator.id)
                    .filter(|id| !matches!(id, oxc_ast::ast::BindingPattern::BindingIdentifier(_))),
                _ => None,
            },
            row_per_pass: !for_of.r#await
                && matches!(
                    &for_of.left,
                    oxc_ast::ast::ForStatementLeft::VariableDeclaration(row) if !row.kind.is_var()
                ),
        })
    }

    /// Every `it` / `test` registration of the loop body whose callback
    /// calls `param`, in source order. `None` when the body holds a
    /// statement the reading does not follow.
    fn registrations_calling(
        &self,
        param: &str,
        from_runner: impl Fn(&str) -> bool,
    ) -> Option<Vec<&'a Statement<'a>>> {
        let mut found = Vec::new();
        for stmt in self.registrations {
            if setup(stmt) {
                continue;
            }
            let (runner @ ("it" | "test"), call) = bare_call(stmt)? else {
                return None;
            };
            if !from_runner(runner) || !plain_callback(call) || call.arguments.len() != 2 {
                return None;
            }
            if callback_calls(call, param) {
                found.push(stmt);
            }
        }
        (!found.is_empty()).then_some(found)
    }

    fn imported_argument(
        &self,
        call: &'a CallExpression<'a>,
        slot: usize,
        imports: &[TypeScriptImport],
    ) -> Option<&'a str> {
        if call.arguments.len() != self.params.len()
            || call
                .arguments
                .iter()
                .any(|arg| matches!(arg, Argument::SpreadElement(_)))
        {
            return None;
        }
        let Argument::Identifier(actual) = call.arguments.get(slot)? else {
            return None;
        };
        let name = actual.name.as_str();
        if is_empty_literal(call.arguments[self.table_slot].as_expression()?) {
            return None;
        }
        imports
            .iter()
            .any(|i| {
                i.local == name && !i.namespace && i.source.starts_with('.') && i.imported.is_some()
            })
            .then_some(name)
    }
}

/// `if (!Array.isArray(T)) { T = Object.entries(T).map((e) => ...); }`: the
/// one statement allowed ahead of a credited suite. An array table passes
/// through as written and an object table becomes one row per own key, so a
/// literal that has an entry still has one when the loop starts.
fn normalizes_table(stmt: &Statement<'_>, table: &str) -> bool {
    let Statement::IfStatement(branch) = stmt else {
        return false;
    };
    if branch.alternate.is_some() {
        return false;
    }
    let Expression::UnaryExpression(not) = runtime_expression(&branch.test) else {
        return false;
    };
    let Expression::CallExpression(is_array) = runtime_expression(&not.argument) else {
        return false;
    };
    if not.operator != oxc_syntax::operator::UnaryOperator::LogicalNot
        || is_array.optional
        || !is_array
            .callee
            .is_specific_member_access("Array", "isArray")
        || !matches!(is_array.arguments.as_slice(), [Argument::Identifier(arg)] if arg.name == table)
    {
        return false;
    }
    let assignment = match &branch.consequent {
        Statement::BlockStatement(block) => match block.body.as_slice() {
            [only] => only,
            _ => return false,
        },
        other => other,
    };
    let Statement::ExpressionStatement(assignment) = assignment else {
        return false;
    };
    let Expression::AssignmentExpression(assignment) = &assignment.expression else {
        return false;
    };
    use oxc_ast::ast::AssignmentTarget;
    let AssignmentTarget::AssignmentTargetIdentifier(target) = &assignment.left else {
        return false;
    };
    let Expression::CallExpression(map) = runtime_expression(&assignment.right) else {
        return false;
    };
    let Expression::StaticMemberExpression(method) = &map.callee else {
        return false;
    };
    let Expression::CallExpression(entries) = &method.object else {
        return false;
    };
    // The callback is an expression over its one plain parameter and names
    // nothing else, so it cannot reach the table, the function under test or
    // a matcher; what it returns only reshapes the entry into a row.
    let entry_only = match map.arguments.as_slice() {
        [Argument::ArrowFunctionExpression(arrow)] => {
            let entry = match arrow.params.items.as_slice() {
                [only] if only.initializer.is_none() => only.pattern.get_identifier_name(),
                _ => None,
            };
            let mut named = References::default();
            named.visit_arrow_function_expression(arrow);
            !arrow.r#async
                && arrow.expression
                && arrow.params.rest.is_none()
                && entry.is_some_and(|entry| named.0.iter().all(|name| *name == entry.as_str()))
        }
        _ => false,
    };
    target.name == table
        && assignment.operator == oxc_syntax::operator::AssignmentOperator::Assign
        && !map.optional
        && !entries.optional
        && method.property.name == "map"
        && entry_only
        && entries
            .callee
            .is_specific_member_access("Object", "entries")
        && matches!(entries.arguments.as_slice(), [Argument::Identifier(arg)] if arg.name == table)
}

/// A declaration that runs nothing: `let cwd;`.
fn bare_declaration(stmt: &Statement<'_>) -> bool {
    matches!(stmt, Statement::VariableDeclaration(declaration)
        if declaration.declarations.iter().all(|declarator| declarator.init.is_none()))
}

/// Every name a node reads or assigns.
#[derive(Default)]
struct References(Vec<String>);

impl<'a> Visit<'a> for References {
    fn visit_identifier_reference(&mut self, id: &oxc_ast::ast::IdentifierReference<'a>) {
        self.0.push(id.name.to_string());
    }
}

/// An assignment or `++` / `--` anywhere in a node.
#[derive(Default)]
struct Writes(bool);

impl<'a> Visit<'a> for Writes {
    fn visit_assignment_expression(&mut self, _: &oxc_ast::ast::AssignmentExpression<'a>) {
        self.0 = true;
    }
    fn visit_update_expression(&mut self, _: &oxc_ast::ast::UpdateExpression<'a>) {
        self.0 = true;
    }
}

/// Spans of every callee in `stmt` that is `param` behind parentheses or
/// TypeScript casts: `(function_ as unknown as Fn)(...)`.
struct CalleeSpans<'p> {
    param: &'p str,
    spans: Vec<(usize, usize)>,
}

impl<'a> Visit<'a> for CalleeSpans<'_> {
    fn visit_call_expression(&mut self, call: &CallExpression<'a>) {
        if matches!(runtime_expression(&call.callee), Expression::Identifier(id) if id.name == self.param)
        {
            let span = oxc_span::GetSpan::span(&call.callee);
            self.spans.push((span.start as usize, span.end as usize));
        }
        walk::walk_call_expression(self, call);
    }
}

impl<'a> Suite<'a> {
    /// The suite registers its test for every row of a table that has one:
    /// nothing ahead of the loop but the table normalization and bare
    /// declarations, and a loop body of declarations and registrations only,
    /// none of which can leave it early.
    fn always_registers(&self, stmt: &Statement<'a>) -> bool {
        let table = self.params[self.table_slot];
        let prelude_ok = match self.prelude {
            [] => true,
            [only] => normalizes_table(only, table),
            _ => false,
        };
        let Some(position) = self
            .registrations
            .iter()
            .position(|candidate| std::ptr::eq(candidate, stmt))
        else {
            return false;
        };
        prelude_ok
            && self.suite_prelude.iter().all(bare_declaration)
            && position < self.registrations.len()
            && self.row_per_pass
            && self.registrations.iter().all(|other| {
                // A `var` is one binding for every pass: each callback would
                // see the last row's value.
                matches!(other, Statement::VariableDeclaration(local) if !local.kind.is_var())
                    || matches!(bare_call(other), Some(("it" | "test", _)))
            })
            && !self.registrations.iter().any(may_exit_early)
    }

    /// The callee spans of `param` in the callback of `stmt`, when each can
    /// hold `arg` on one line and the title assigns nothing.
    fn call_sites(
        stmt: &Statement<'a>,
        param: &str,
        arg: &str,
        source: &str,
    ) -> Option<Vec<(usize, usize)>> {
        let (_, registration) = bare_call(stmt)?;
        let [title, callback] = registration.arguments.as_slice() else {
            return None;
        };
        // A title is evaluated while the loop runs: an assignment in it could
        // change what the callback later compares.
        let mut title_writes = Writes::default();
        title_writes.visit_argument(title);
        if title_writes.0 {
            return None;
        }
        let mut callees = CalleeSpans {
            param,
            spans: Vec::new(),
        };
        callees.visit_argument(callback);
        let fits = |(from, to): &(usize, usize)| {
            source
                .get(*from..*to)
                .is_some_and(|hole| hole.len() >= arg.len() && !hole.contains('\n'))
        };
        (!callees.spans.is_empty() && callees.spans.iter().all(fits)).then_some(callees.spans)
    }

    /// #19086: this call hands the suite a literal table with an entry, and
    /// the suite registers `stmt` for every row, so the registration can be
    /// read as written for the function the call passes.
    fn credits(
        &self,
        stmt: &Statement<'a>,
        param: &str,
        arg: &str,
        table: &Expression<'a>,
        table_uses: &TableUses,
        source: &str,
    ) -> bool {
        // An object table is iterable only through the normalization.
        let iterable = matches!(runtime_expression(table), Expression::ArrayExpression(_))
            || !self.prelude.is_empty();
        // A header that takes rows apart throws on a row it cannot, while
        // the file is collected, and the suite then registers nothing
        // (review of #19085). Every row must be a literal the pattern is
        // known to fit. The normalization passes an array table through as
        // written; the rows it builds from an object table are not known.
        let header_fits = self.row_pattern.is_none_or(|pattern| {
            matches!(table_value(table), TableValue::Array(rows) if pattern_fits(pattern, &rows))
        });
        has_a_row(table)
            && iterable
            && header_fits
            && table_uses.object_is_global()
            && self.always_registers(stmt)
            && Self::call_sites(stmt, param, arg, source).is_some()
    }

    /// The registration read as if written for `arg`: every call of `param`
    /// in it becomes a call of the imported function, in place, so offsets
    /// and lines stay those of the file. `None` when a call site is too
    /// short to hold the name.
    fn registration_for(
        &self,
        stmt: &Statement<'a>,
        param: &str,
        arg: &str,
        file: &Path,
        source: &SourceText<'_>,
        scope: &TestScope,
    ) -> Option<TypeScriptTest> {
        let span = oxc_span::GetSpan::span(stmt);
        let (start, end) = (span.start as usize, span.end as usize);
        let spans = Self::call_sites(stmt, param, arg, source)?;
        let original: &str = &source[..];
        // Everything outside the registration is blanked, line breaks kept.
        let mut text: Vec<u8> = original
            .bytes()
            .map(|byte| if byte == b'\n' { b'\n' } else { b' ' })
            .collect();
        text[start..end].copy_from_slice(&original.as_bytes()[start..end]);
        for (from, to) in spans {
            let hole = text.get_mut(from..to)?;
            hole.fill(b' ');
            let at = hole.len() - arg.len();
            hole[at..].copy_from_slice(arg.as_bytes());
        }
        let text = String::from_utf8(text).ok()?;
        let allocator = oxc_allocator::Allocator::default();
        let parsed = Parser::new(&allocator, &text, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let [registration] = parsed.program.body.as_slice() else {
            return None;
        };
        test_from_statement(
            registration,
            file,
            &SourceText::new(&text),
            &[],
            &scope.assertion_bindings,
            &[],
            None,
        )
    }
}

impl Identities {
    fn unique(&self, name: &str) -> bool {
        self.0.get(name).is_some_and(|u| u.bindings == 1)
    }

    // The loop reads its table parameter. Additional uses may inspect or
    // normalize its entries, but cannot empty it, replace it or expose it
    // to another function before registration.
    fn table_reaches_loop(&self, name: &str) -> bool {
        self.0.get(name).is_some_and(|u| {
            u.bindings == 1
                && u.references == 1 + u.table_normalization_uses
                && (u.table_normalization_uses == 0
                    || ["Array", "Object"]
                        .iter()
                        .all(|global| self.0.get(*global).is_none_or(|u| u.bindings == 0)))
        })
    }

    fn called_only(&self, name: &str) -> bool {
        self.0
            .get(name)
            .is_some_and(|u| u.bindings == 1 && u.references > 0 && u.references == u.direct_calls)
    }
}

/// One local suite, one of its function parameters, the registrations that
/// call it and the suite's top-level calls.
struct Invocations<'a> {
    suite: Suite<'a>,
    slot: usize,
    param: &'a str,
    registrations: Vec<&'a Statement<'a>>,
    calls: Vec<&'a CallExpression<'a>>,
    /// Names the file binds exactly once.
    bound_once: std::rc::Rc<std::collections::BTreeSet<String>>,
    /// Every name the file binds.
    bound: std::rc::Rc<std::collections::BTreeSet<String>>,
    /// Top-level `const NAME = init` bound once and named once.
    named_tables: std::rc::Rc<BTreeMap<&'a str, &'a Expression<'a>>>,
    function: &'a Function<'a>,
    /// How often the file names `param`.
    param_references: usize,
}

impl<'a> Invocations<'a> {
    /// `Suite::credits`, for an import no other binding of the file can
    /// stand in for: the registration is read with the import's name in
    /// place of the parameter, so a second binding of that name inside the
    /// suite would be read as the import.
    fn credits(
        &self,
        stmt: &Statement<'a>,
        arg: &str,
        call: &CallExpression<'a>,
        table_uses: &TableUses,
        imports: &[TypeScriptImport],
        source: &str,
    ) -> bool {
        let Some(table) = self.table(call) else {
            return false;
        };
        // The call passes the function, the table and constants: another
        // function or value handed to the suite could stand between the
        // result and the assertion.
        let others_are_constants = call.arguments.iter().enumerate().all(|(slot, argument)| {
            slot == self.slot
                || slot == self.suite.table_slot
                || argument
                    .as_expression()
                    .is_some_and(|value| match runtime_expression(value) {
                        Expression::StringLiteral(_)
                        | Expression::NumericLiteral(_)
                        | Expression::BooleanLiteral(_) => true,
                        Expression::TemplateLiteral(template) => template.expressions.is_empty(),
                        _ => false,
                    })
        });
        others_are_constants
            && self.slot != self.suite.table_slot
            && self.bound_once.contains(arg)
            && self.names_stay_put(stmt, arg, table, imports, source)
            && self
                .suite
                .credits(stmt, self.param, arg, table, table_uses, source)
    }

    /// The table this call hands the suite: the argument itself, or
    /// (#19527) the initializer of the top-level `const` it names, when the
    /// file binds that name once and names it nowhere but in this call, so
    /// nothing can have changed it and no other call has consumed its rows,
    /// and the declaration stands before the call.
    fn table(&self, call: &CallExpression<'a>) -> Option<&'a Expression<'a>> {
        let argument = call.arguments.get(self.suite.table_slot)?;
        if let Argument::Identifier(named) = argument {
            // A `const` read before its declaration runs throws, and the
            // file then registers nothing.
            return self
                .named_tables
                .get(named.name.as_str())
                .copied()
                .filter(|init| init.span().end <= call.span.start);
        }
        let call: &'a CallExpression<'a> = self
            .calls
            .iter()
            .copied()
            .find(|known| std::ptr::eq(*known, call))?;
        call.arguments[self.suite.table_slot].as_expression()
    }

    /// What the registration compares is fixed by the registration itself:
    /// - the parameter is named nowhere but as the callee of the calls the
    ///   reading replaces, so no expected value is computed from it;
    /// - the suite does not name the import, and the table names neither the
    ///   import, nor anything of Vitest's, nor a local of the file
    ///   (`[[1, f(1)]]`, `[[1, expect.anything()]]`, `[[1, E]]`): only
    ///   globals and other imports;
    /// - every import the registration reads is bound once in the file, so
    ///   `expect` there is the import and not a local of the suite.
    fn names_stay_put(
        &self,
        stmt: &Statement<'a>,
        arg: &str,
        table: &Expression<'a>,
        imports: &[TypeScriptImport],
        source: &str,
    ) -> bool {
        let replaced: usize = self
            .registrations
            .iter()
            .filter_map(|stmt| Suite::call_sites(stmt, self.param, arg, source))
            .map(|spans| spans.len())
            .sum();
        let mut in_suite = References::default();
        in_suite.visit_function(self.function, oxc_syntax::scope::ScopeFlags::empty());
        let mut in_table = References::default();
        in_table.visit_expression(table);
        let mut in_registration = References::default();
        in_registration.visit_statement(stmt);
        let from_vitest = |name: &String| {
            imports
                .iter()
                .any(|i| i.local == *name && i.source == "vitest")
        };
        replaced == self.param_references
            && !in_suite.0.iter().any(|name| name == arg)
            && !in_table.0.iter().any(|name| {
                name == arg
                    || from_vitest(name)
                    || (self.bound.contains(name) && !imports.iter().any(|i| i.local == *name))
            })
            && in_registration
                .0
                .iter()
                .filter(|name| imports.iter().any(|i| i.local == **name))
                .all(|name| self.bound_once.contains(name))
    }
}

fn invocations<'a>(
    program: &'a Program<'a>,
    source: &SourceText<'_>,
    imports: &[TypeScriptImport],
) -> Vec<Invocations<'a>> {
    let from_vitest = |name: &str| {
        imports
            .iter()
            .any(|i| i.source == "vitest" && i.local == name && i.imported.as_deref() == Some(name))
    };
    let mut found = Vec::new();
    if !from_vitest("describe") {
        return found;
    }
    let identities = std::cell::OnceCell::new();
    let bound_once: std::cell::OnceCell<std::rc::Rc<std::collections::BTreeSet<String>>> =
        std::cell::OnceCell::new();
    let bound: std::cell::OnceCell<std::rc::Rc<std::collections::BTreeSet<String>>> =
        std::cell::OnceCell::new();
    let named_tables: std::cell::OnceCell<std::rc::Rc<BTreeMap<&'a str, &'a Expression<'a>>>> =
        std::cell::OnceCell::new();
    for function in program.body.iter().filter_map(local_function) {
        let uses = identities.get_or_init(|| {
            let mut index = Identities::default();
            index.visit_program(program);
            index
        });
        let Some(suite) = Suite::from_function(function, source) else {
            continue;
        };
        if !uses.called_only("describe")
            || !uses.table_reaches_loop(suite.params[suite.table_slot])
            || !uses.unique(suite.name)
            || uses.0.contains_key("eval")
        {
            continue;
        }
        let calls: Vec<_> = program
            .body
            .iter()
            .filter_map(bare_call)
            .filter(|(name, _)| *name == suite.name)
            .map(|(_, call)| call)
            .collect();
        if calls.is_empty() || uses.0[suite.name].references != calls.len() {
            continue;
        }
        for (slot, param) in suite.params.iter().enumerate() {
            if !uses.called_only(param) {
                continue;
            }
            let Some(registrations) = suite
                .registrations_calling(param, |name| from_vitest(name) && uses.called_only(name))
            else {
                continue;
            };
            // One suite value per parameter keeps the borrow simple; a
            // suite has a handful of parameters at most.
            let Some(suite) = Suite::from_function(function, source) else {
                continue;
            };
            let bound_once = bound_once
                .get_or_init(|| {
                    std::rc::Rc::new(
                        uses.0
                            .iter()
                            .filter(|(_, uses)| uses.bindings == 1)
                            .map(|(name, _)| name.clone())
                            .collect(),
                    )
                })
                .clone();
            found.push(Invocations {
                suite,
                slot,
                param,
                registrations,
                calls: calls.clone(),
                bound_once,
                bound: bound
                    .get_or_init(|| {
                        std::rc::Rc::new(
                            uses.0
                                .iter()
                                .filter(|(_, uses)| uses.bindings > 0)
                                .map(|(name, _)| name.clone())
                                .collect(),
                        )
                    })
                    .clone(),
                named_tables: named_tables
                    .get_or_init(|| {
                        std::rc::Rc::new(
                            program
                                .body
                                .iter()
                                .filter_map(|stmt| {
                                    let Statement::VariableDeclaration(declared) = stmt else {
                                        return None;
                                    };
                                    let [only] = declared.declarations.as_slice() else {
                                        return None;
                                    };
                                    let name = owners::binding_identifier_name(&only.id)?;
                                    let used = uses.0.get(name)?;
                                    (declared.kind.is_const()
                                        && used.bindings == 1
                                        && used.references == 1)
                                        .then_some((name, only.init.as_ref()?))
                                })
                                .collect(),
                        )
                    })
                    .clone(),
                function,
                param_references: uses.0.get(*param).map_or(0, |uses| uses.references),
            });
        }
    }
    found
}

/// Source offsets of the registrations #19086 credits at every call of their
/// suite: each is read through the calls, so none is an unindexed test.
pub(super) fn credited_registration_starts<'a>(
    program: &'a Program<'a>,
    source: &SourceText<'_>,
    imports: &[TypeScriptImport],
) -> Vec<usize> {
    let mut starts = Vec::new();
    let found = invocations(program, source, imports);
    if found.is_empty() {
        return starts;
    }
    let table_uses = TableUses::of_program(program);
    for found in &found {
        for stmt in &found.registrations {
            let credited = found.calls.iter().all(|call| {
                found
                    .suite
                    .imported_argument(call, found.slot, imports)
                    .is_some_and(|arg| found.credits(stmt, arg, call, &table_uses, imports, source))
            });
            if credited && let Some(call) = statement_call(stmt) {
                starts.push(call.span.start as usize);
            }
        }
    }
    starts
}

pub(super) fn collect<'a>(
    program: &'a Program<'a>,
    file: &Path,
    source: &SourceText<'_>,
    imports: &[TypeScriptImport],
    scope: &TestScope,
    tests: &mut Vec<TypeScriptTest>,
) {
    for found in invocations(program, source, imports) {
        let suite = &found.suite;
        let Some(template) = found.registrations.first().and_then(|stmt| {
            test_from_statement(
                stmt,
                file,
                source,
                &[],
                &scope.assertion_bindings,
                &[],
                None,
            )
        }) else {
            continue;
        };
        for call in &found.calls {
            let Some(arg) = suite.imported_argument(call, found.slot, imports) else {
                continue;
            };
            let call_line = source.line_for_offset(call.span.start as usize);
            let name = format!("{} ({} tests)", suite.name, arg);
            let credited: Option<Vec<TypeScriptTest>> = found
                .registrations
                .iter()
                .map(|stmt| {
                    found
                        .credits(stmt, arg, call, &scope.table_uses, imports, source)
                        .then(|| {
                            suite.registration_for(stmt, found.param, arg, file, source, scope)
                        })
                        .flatten()
                })
                .collect();
            if let Some(credited) = credited {
                for mut test in credited {
                    test.name = name.clone();
                    test.local_name = name.clone();
                    test.factory_call_line = Some(call_line);
                    tests.push(test);
                }
                continue;
            }
            let mut test = template.clone();
            test.line = call_line;
            test.name = name.clone();
            test.local_name = name;
            // Keep the source registration for display; the reach view
            // binds the invoked parameter to the import at this invocation.
            test.body_text = source[call.span.start as usize..call.span.end as usize].to_string();
            test.reach_body_text = Some(format!("{arg}()"));
            test.assertions.clear();
            test.assertion_admission = TypeScriptAssertionAdmission::Unresolved;
            test.conditional_registration = Some(suite.guard.clone());
            test.factory_call_line = Some(test.line);
            tests.push(test);
        }
    }
}
