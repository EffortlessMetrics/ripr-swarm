//! Inline `test.each` / `it.each` table rows as concrete cases.
//!
//! `test.each([[999, "silver"], [1000, "gold"]])("...", (points, tier) =>
//! { expect(loyaltyTier(points)).toBe(tier); })` runs the callback once per
//! row. When every row is an inline array of literals in the same call and
//! the callback's plain parameters bind the row positions, each row is read
//! as the callback body with the parameters replaced by that row's literals:
//! the input literals reach the boundary witness and the expected literal is
//! the assertion's expected value, exactly as a hand-written test per row.
//!
//! Fail-closed: anything else returns `None` and the caller keeps the
//! row-parameter assertions (`typescript_table_case_unresolved`). That
//! covers a table that is a variable, a spread or a non-literal cell, object
//! rows, destructured, defaulted or rest parameters, rows whose length
//! differs from the parameter count (apart from the guarded optional array
//! in RIPR-SPEC-0250 rule 4), a parameter used anywhere other than a
//! plain read inside parentheses or brackets (a member name, an object key
//! or shorthand, an assignment, a statement of its own), a parameter
//! re-declared or shadowed in the body, a nested `function`, template
//! substitutions, regular-expression literals, a non-ASCII parameter or
//! body, or a substituted body that does not re-parse. An assertion that a
//! guard on a row parameter governs is left out (`table_row_guards`, #22013).

use super::*;

/// Rows beyond this bound leave the table unresolved.
pub(super) const MAX_TABLE_ROWS: usize = 64;

/// Ban on a statement list that holds dynamic-code routes (`eval`, `with`, a
/// `\u` escape) that could rewrite a table the scanner counted as untouched.
/// Shared by every path that decides a table is never reassigned by counting
/// its name. A slice that parses as a function body is judged on its syntax
/// tree (#12572); unparseable text and any `\u` substring keep the whole-word
/// backstop, which refuses `eval` and `with` anywhere.
pub(crate) fn statement_list_has_dynamic_code(list_text: &str) -> bool {
    if list_text.contains("\\u") {
        return true;
    }
    let substring = || {
        super::match_object_guard::whole_word_count(list_text, "eval") > 0
            || super::match_object_guard::whole_word_count(list_text, "with") > 0
    };
    match statement_list_dynamic_on_parse(list_text) {
        Some(found) => found,
        None => substring(),
    }
}

/// Whether a wrapped parse of `list_text` names `eval` or a `with` statement.
fn statement_list_dynamic_on_parse(list_text: &str) -> Option<bool> {
    // `async` so the body of an async test that awaits setup still parses
    // (#12572); a test body is never a generator.
    let wrapped = format!("async function __ripr_stmt_list() {{\n{list_text}\n}}");
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &wrapped, oxc_span::SourceType::ts()).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let oxc_ast::ast::Statement::FunctionDeclaration(function) = parsed.program.body.first()?
    else {
        return None;
    };
    let body = function.body.as_ref()?;
    let mut finder = StatementListDynamicFinder(false, 0);
    for stmt in &body.statements {
        oxc_ast_visit::Visit::visit_statement(&mut finder, stmt);
    }
    Some(finder.0)
}

/// Sets its flag on a `with` statement and on `eval` as a reference, a
/// binding, a property name (`globalThis.eval`) or a whole word in a
/// computed member key (`globalThis["eval"]`), so an indirect eval is refused
/// like a direct one. The second field is the computed-key nesting depth.
struct StatementListDynamicFinder(bool, u32);

impl<'a> oxc_ast_visit::Visit<'a> for StatementListDynamicFinder {
    fn visit_with_statement(&mut self, _it: &oxc_ast::ast::WithStatement<'a>) {
        self.0 = true;
    }
    fn visit_identifier_reference(&mut self, it: &oxc_ast::ast::IdentifierReference<'a>) {
        self.0 |= it.name.as_str() == "eval";
    }
    fn visit_identifier_name(&mut self, it: &oxc_ast::ast::IdentifierName<'a>) {
        self.0 |= it.name.as_str() == "eval";
    }
    fn visit_binding_identifier(&mut self, it: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.0 |= it.name.as_str() == "eval";
    }
    /// A quoted or computed key in a destructuring pattern reads that
    /// property like a computed member does: `const {"eval": run} =
    /// globalThis` binds the same function as `globalThis["eval"]`.
    fn visit_binding_property(&mut self, it: &oxc_ast::ast::BindingProperty<'a>) {
        self.1 += 1;
        oxc_ast_visit::Visit::visit_property_key(self, &it.key);
        self.1 -= 1;
        oxc_ast_visit::Visit::visit_binding_pattern(self, &it.value);
    }
    fn visit_assignment_target_property_property(
        &mut self,
        it: &oxc_ast::ast::AssignmentTargetPropertyProperty<'a>,
    ) {
        self.1 += 1;
        oxc_ast_visit::Visit::visit_property_key(self, &it.name);
        self.1 -= 1;
        oxc_ast_visit::Visit::visit_assignment_target_maybe_default(self, &it.binding);
    }
    fn visit_computed_member_expression(
        &mut self,
        it: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        oxc_ast_visit::Visit::visit_expression(self, &it.object);
        self.1 += 1;
        oxc_ast_visit::Visit::visit_expression(self, &it.expression);
        self.1 -= 1;
    }
    fn visit_string_literal(&mut self, it: &oxc_ast::ast::StringLiteral<'a>) {
        self.0 |= self.1 > 0 && names_dynamic_word(it.value.as_str());
    }
    fn visit_template_element(&mut self, it: &oxc_ast::ast::TemplateElement<'a>) {
        let text = it
            .value
            .cooked
            .as_ref()
            .map_or(it.value.raw.as_str(), |cooked| cooked.as_str());
        self.0 |= self.1 > 0 && names_dynamic_word(text);
    }
}

/// Whether a computed-key text names `eval` or `with` as a whole word.
fn names_dynamic_word(text: &str) -> bool {
    super::match_object_guard::whole_word_count(text, "eval") > 0
        || super::match_object_guard::whole_word_count(text, "with") > 0
}

const HIDDEN_ROUTE_WORDS: [&str; 5] = ["eval", "with", "Function", "arguments", "this"];

/// Whether `text` names a route that can rewrite row data behind the
/// literal table: `eval`, `with`, `Function`, `arguments` or `this`, or
/// `new.target`. Decided on a real parse when the text parses (so a word
/// inside a string, template text or comment is not a route), and on the
/// whole-word substring check, which refuses the words anywhere, when it
/// does not.
fn has_hidden_mutation_route(text: &str) -> bool {
    let substring = || {
        HIDDEN_ROUTE_WORDS
            .iter()
            .any(|word| super::match_object_guard::whole_word_count(text, word) > 0)
    };
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, text, oxc_span::SourceType::ts()).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return substring();
    }
    let mut finder = HiddenRouteFinder(false, 0);
    oxc_ast_visit::Visit::visit_program(&mut finder, &parsed.program);
    finder.0
}

/// Sets its flag on any identifier-like name in [`HIDDEN_ROUTE_WORDS`]
/// (references, bindings, labels and property names, so `globalThis.eval`
/// is a route), on `this`, on `new.target`/`import.meta` and on `with`.
struct HiddenRouteFinder(bool, u32);

impl<'a> oxc_ast_visit::Visit<'a> for HiddenRouteFinder {
    fn visit_identifier_name(&mut self, it: &oxc_ast::ast::IdentifierName<'a>) {
        self.0 |= HIDDEN_ROUTE_WORDS.contains(&it.name.as_str());
    }
    fn visit_identifier_reference(&mut self, it: &oxc_ast::ast::IdentifierReference<'a>) {
        self.0 |= HIDDEN_ROUTE_WORDS.contains(&it.name.as_str());
    }
    fn visit_binding_identifier(&mut self, it: &oxc_ast::ast::BindingIdentifier<'a>) {
        self.0 |= HIDDEN_ROUTE_WORDS.contains(&it.name.as_str());
    }
    fn visit_label_identifier(&mut self, it: &oxc_ast::ast::LabelIdentifier<'a>) {
        self.0 |= HIDDEN_ROUTE_WORDS.contains(&it.name.as_str());
    }
    fn visit_this_expression(&mut self, _it: &oxc_ast::ast::ThisExpression) {
        self.0 = true;
    }
    fn visit_meta_property(&mut self, _it: &oxc_ast::ast::MetaProperty<'a>) {
        self.0 = true;
    }
    fn visit_with_statement(&mut self, _it: &oxc_ast::ast::WithStatement<'a>) {
        self.0 = true;
    }
    /// A quoted or computed key in a destructuring pattern reads that
    /// property like a computed member does: `const {"eval": run} =
    /// globalThis` binds the same function as `globalThis["eval"]`.
    fn visit_binding_property(&mut self, it: &oxc_ast::ast::BindingProperty<'a>) {
        self.1 += 1;
        oxc_ast_visit::Visit::visit_property_key(self, &it.key);
        self.1 -= 1;
        oxc_ast_visit::Visit::visit_binding_pattern(self, &it.value);
    }
    fn visit_assignment_target_property_property(
        &mut self,
        it: &oxc_ast::ast::AssignmentTargetPropertyProperty<'a>,
    ) {
        self.1 += 1;
        oxc_ast_visit::Visit::visit_property_key(self, &it.name);
        self.1 -= 1;
        oxc_ast_visit::Visit::visit_assignment_target_maybe_default(self, &it.binding);
    }
    /// `globalThis["eval"]` reaches the same route as `globalThis.eval`, and
    /// so does `globalThis["eval" + ""]`, so inside a computed member key
    /// a string or template text that holds a
    /// hidden word as a whole word is a route. A string anywhere else (a
    /// title, an expected value) is not.
    fn visit_computed_member_expression(
        &mut self,
        it: &oxc_ast::ast::ComputedMemberExpression<'a>,
    ) {
        oxc_ast_visit::Visit::visit_expression(self, &it.object);
        self.1 += 1;
        oxc_ast_visit::Visit::visit_expression(self, &it.expression);
        self.1 -= 1;
    }
    fn visit_string_literal(&mut self, it: &oxc_ast::ast::StringLiteral<'a>) {
        self.0 |= self.1 > 0 && text_names_hidden_word(it.value.as_str());
    }
    fn visit_template_element(&mut self, it: &oxc_ast::ast::TemplateElement<'a>) {
        let text = it
            .value
            .cooked
            .as_ref()
            .map_or(it.value.raw.as_str(), |cooked| cooked.as_str());
        self.0 |= self.1 > 0 && text_names_hidden_word(text);
    }
}

/// Whether `text` holds a hidden-route word as a whole word.
fn text_names_hidden_word(text: &str) -> bool {
    HIDDEN_ROUTE_WORDS
        .iter()
        .any(|word| super::match_object_guard::whole_word_count(text, word) > 0)
}

/// Like [`row_text_is_inert`], but accepts a `{ ... }` block slice by parsing
/// it as a function body (#12572).
pub(crate) fn block_text_is_inert(block_text: &str) -> bool {
    let trimmed = block_text.trim();
    if trimmed.starts_with('{') && trimmed.ends_with('}') {
        // `async` so an awaiting loop block still parses (#12572).
        row_text_is_inert(&format!("async function __ripr_block() {trimmed}"))
    } else {
        row_text_is_inert(block_text)
    }
}

/// The one guard every row-table entry path runs on its whole call text
/// (registration plus callback) before a row literal is substituted.
///
/// A row table is read as concrete literals only when nothing in the call
/// can reach the shared rows or the parameters by a route the scanner does
/// not follow: `eval`, `Function`, `with`, `arguments`, `this`, `new.target`,
/// and any backslash outside a string or template (`\u` identifier escapes)
/// are refused wherever they appear in code, and so is a `/` that could open
/// a regular expression. The lexer pass skips quoted text and comments, and so
/// does the syntax-tree backstop below when the text parses, so a title such
/// as `"this works"` or `"handles input with spaces"` resolves (#12253),
/// while a computed key such as `globalThis["eval"]` is still a route; text
/// that does not parse keeps the whole-word check, which refuses those words
/// even inside strings and comments.
/// Fails closed on anything it cannot lex.
pub(crate) fn row_text_is_inert(text: &str) -> bool {
    // Lexer-independent backstop, so a lexing gap (an odd regex or quote)
    // cannot hide a mutation route. A text that parses is judged on its
    // syntax tree, where quoted text and comments are not code (#12253); a
    // text that does not parse keeps the substring check, which refuses the
    // words anywhere.
    if text.contains("\\u") || has_hidden_mutation_route(text) {
        return false;
    }
    #[derive(Clone, Copy, PartialEq)]
    enum Mode {
        Template,
        Expr(usize),
    }
    let bytes = text.as_bytes();
    let mut modes: Vec<Mode> = vec![Mode::Expr(0)];
    let mut idx = 0;
    while idx < bytes.len() {
        let byte = bytes[idx];
        match modes.last().copied() {
            Some(Mode::Template) => match byte {
                b'\\' => idx += 2,
                b'`' => {
                    modes.pop();
                    idx += 1;
                }
                b'$' if bytes.get(idx + 1) == Some(&b'{') => {
                    modes.push(Mode::Expr(0));
                    idx += 2;
                }
                _ => idx += 1,
            },
            Some(Mode::Expr(depth)) => match byte {
                b'\\' => return false,
                b'`' => {
                    modes.push(Mode::Template);
                    idx += 1;
                }
                b'"' | b'\'' => {
                    let mut at = idx + 1;
                    loop {
                        match bytes.get(at) {
                            None | Some(b'\n') => return false,
                            Some(b'\\') => at += 2,
                            Some(quote) if *quote == byte => break,
                            Some(_) => at += 1,
                        }
                    }
                    idx = at + 1;
                }
                b'/' => match bytes.get(idx + 1) {
                    Some(b'/') => {
                        idx = text[idx..].find('\n').map_or(bytes.len(), |end| idx + end);
                    }
                    Some(b'*') => match text.get(idx + 2..).and_then(|rest| rest.find("*/")) {
                        Some(end) => idx += 2 + end + 2,
                        None => return false,
                    },
                    // Any other `/` is a division or a regex literal, and a
                    // lexer cannot tell them apart without parsing: refuse.
                    _ => return false,
                },
                b'{' => {
                    if let Some(last) = modes.last_mut() {
                        *last = Mode::Expr(depth + 1);
                    }
                    idx += 1;
                }
                b'}' => {
                    if depth == 0 {
                        if modes.len() == 1 {
                            return false;
                        }
                        modes.pop();
                    } else if let Some(last) = modes.last_mut() {
                        *last = Mode::Expr(depth - 1);
                    }
                    idx += 1;
                }
                _ if is_identifier_start(byte) => {
                    let end = idx
                        + bytes[idx..]
                            .iter()
                            .take_while(|byte| is_identifier_part(**byte))
                            .count();
                    let word = &text[idx..end];
                    if matches!(word, "eval" | "with" | "Function" | "arguments" | "this") {
                        return false;
                    }
                    if word == "new" && text[end..].trim_start().starts_with('.') {
                        return false;
                    }
                    idx = end;
                }
                _ if byte.is_ascii_whitespace() => idx += 1,
                _ => {
                    idx += 1;
                }
            },
            None => return false,
        }
    }
    modes.len() == 1
}

/// The assertions of every row of an inline literal table, or `None` when
/// the table is not resolvable (see the module documentation).
pub(crate) fn table_row_assertions(
    call: &oxc_ast::ast::CallExpression<'_>,
    callback: &oxc_ast::ast::Argument<'_>,
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
) -> Option<Vec<TypeScriptAssertion>> {
    let Expression::CallExpression(each_call) = &call.callee else {
        return None;
    };
    // Calling a generator produces an iterator without executing its body.
    // Keep the registration, but skip both row substitution and the caller's
    // ordinary callback assertion fallback, even for an unresolved table.
    if matches!(callback, oxc_ast::ast::Argument::FunctionExpression(function) if function.generator)
    {
        return Some(Vec::new());
    }
    let text: &str = source;
    let call_text = text.get(call.span.start as usize..call.span.end as usize)?;
    if !row_text_is_inert(call_text) {
        return None;
    }
    let rows = literal_table_rows(each_call, source).or_else(|| {
        let [Argument::ArrayExpression(table)] = each_call.arguments.as_slice() else {
            return None;
        };
        literal_scalar_rows(table, source)
    });
    let Some(rows) = rows else {
        // RIPR-SPEC-0250 rule 4: a positional array cell is normally
        // unresolved. Admit it only for a confirmed Vitest string comparison.
        if bindings.vitest_string_equality()
            && call_text.contains("toMatchObject")
            && let [table] = each_call.arguments.as_slice()
            && let Some(table) = table_array(table)
            && let Some(rows) = array_rows_with(table, source, string_or_string_array)
            && let Some(assertions) =
                callback_case_assertions(callback, &rows, source, bindings, true)
                    .or_else(|| optional_array_assertions(callback, &rows, source, bindings))
            && assertions.len() == rows.len()
            && assertions.iter().all(|assertion| {
                assertion.matcher == "toMatchObject"
                    && assertion.oracle_kind == OracleKind::ExactValue
                    && !assertion.has_dynamic_matcher_arg
            })
        {
            return Some(assertions);
        }
        // Object rows (`{ input, out }`) read through `row.key` (#11196).
        return object_each_assertions(each_call, callback, source, bindings);
    };
    if let Some(assertions) = callback_case_assertions(callback, &rows, source, bindings, true) {
        return Some(assertions);
    }
    // #22013: when a row parameter guard governs an assertion, do not fall back
    // to unsubstituted callback assertions that would credit every table row.
    if let Some((params, _, body_span)) = plain_callback_parameters(callback)
        && rows.iter().all(|row| row.len() == params.len())
        && !callback_writes_row(callback, |name| params.iter().any(|p| p == name))
        && let Some(body) = text.get(body_span)
        && super::table_row_guards::row_guard_governs_an_assertion(body, &params)
    {
        return Some(Vec::new());
    }
    None
}

/// Vitest supplies no value for an omitted trailing parameter. In a callback
/// consisting solely of `if (extra) { ... } else { ... }`, an array (even
/// empty) always selects the first arm. Substitute just the selected block
/// with the usual one-read container guards, preserving its original lines.
fn optional_array_assertions(
    callback: &Argument<'_>,
    rows: &[Vec<String>],
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
) -> Option<Vec<TypeScriptAssertion>> {
    let Argument::ArrowFunctionExpression(arrow) = callback else {
        return None;
    };
    let [Statement::IfStatement(branch)] = arrow.body.statements.as_slice() else {
        return None;
    };
    let (params, callback_span, body_span) = plain_callback_parameters(callback)?;
    let last = params.last()?;
    if !arrow.params.items.last()?.optional
        || !matches!(&branch.test, Expression::Identifier(test) if test.name.as_str() == last)
        || callback_writes_row(callback, |name| params.iter().any(|p| p == name))
    {
        return None;
    }
    let mut assertions = Vec::new();
    for row in rows {
        let selected = if row.len() == params.len() && row.last()?.starts_with('[') {
            &branch.consequent
        } else if row.len() + 1 == params.len() {
            branch.alternate.as_ref()?
        } else {
            return None;
        };
        let Statement::BlockStatement(block) = selected else {
            return None;
        };
        if !matches!(block.body.as_slice(), [Statement::ExpressionStatement(_)]) {
            return None;
        }
        let before = source.get(body_span.start..block.span.start as usize)?;
        let body = source.get(block.span.start as usize..block.span.end as usize)?;
        if !super::object_rows::single_expect_statement(body)
            || (row.len() < params.len()
                && super::match_object_guard::whole_word_count(body, last) > 0)
        {
            return None;
        }
        let body = format!("{}{body}", "\n".repeat(before.matches('\n').count()));
        assertions.extend(substituted_case_assertions(
            source,
            callback_span.clone(),
            body_span.clone(),
            &body,
            &params[..row.len()],
            std::slice::from_ref(row),
            bindings,
            true,
        )?);
    }
    Some(assertions)
}

/// The assertions of `callback` read once per row, each row's cells
/// replacing the callback's plain parameters one to one, or `None` when
/// any row fails closed (see the module documentation). Shared with the
/// RIPR-SPEC-0246 nested-callback forms (`[1, 2].forEach(cb)`, a returned
/// `p.then(cb)`).
pub(crate) fn callback_case_assertions(
    callback: &oxc_ast::ast::Argument<'_>,
    rows: &[Vec<String>],
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
    returns_to_runner: bool,
) -> Option<Vec<TypeScriptAssertion>> {
    let (params, callback_span, body_span) = plain_callback_parameters(callback)?;
    if rows.iter().any(|row| row.len() != params.len())
        || callback_writes_row(callback, |name| params.iter().any(|p| p == name))
    {
        return None;
    }
    let text: &str = source;
    let body = text.get(body_span.clone())?;
    substituted_case_assertions(
        text,
        callback_span,
        body_span,
        body,
        &params,
        rows,
        bindings,
        returns_to_runner,
    )
}

/// Inspect the original callback before replacing a binding or lowering an
/// indexed row to placeholders. Computed keys and default initializers are
/// expressions, so a read there does not make the binding a write target.
pub(super) fn callback_writes_row(
    callback: &oxc_ast::ast::Argument<'_>,
    is_row: impl Fn(&str) -> bool,
) -> bool {
    use oxc_ast::ast::{
        AssignmentTargetPropertyIdentifier, SimpleAssignmentTarget, UnaryExpression, UnaryOperator,
    };
    use oxc_ast_visit::{Visit, walk};

    struct Writes<F> {
        is_row: F,
        found: bool,
    }

    impl<F: Fn(&str) -> bool> Writes<F> {
        fn inspect_receiver(&mut self, expr: &Expression<'_>) {
            if let Some(name) = super::owners::member_root_name(expr) {
                self.found |= (self.is_row)(name);
            }
        }
    }

    impl<'a, F: Fn(&str) -> bool> Visit<'a> for Writes<F> {
        fn visit_simple_assignment_target(&mut self, target: &SimpleAssignmentTarget<'a>) {
            if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = target {
                self.found |= (self.is_row)(id.name.as_str());
            } else if let Some(member) = target.as_member_expression() {
                self.inspect_receiver(member.object());
            } else if let Some(inner) = target.get_expression() {
                self.inspect_receiver(inner);
            }
            walk::walk_simple_assignment_target(self, target);
        }

        fn visit_assignment_target_property_identifier(
            &mut self,
            prop: &AssignmentTargetPropertyIdentifier<'a>,
        ) {
            self.found |= (self.is_row)(prop.binding.name.as_str());
            walk::walk_assignment_target_property_identifier(self, prop);
        }

        fn visit_unary_expression(&mut self, unary: &UnaryExpression<'a>) {
            if unary.operator == UnaryOperator::Delete {
                self.inspect_receiver(&unary.argument);
            }
            walk::walk_unary_expression(self, unary);
        }
    }

    let mut writes = Writes {
        is_row,
        found: false,
    };
    writes.visit_argument(callback);
    writes.found
}

/// The assertions of a callback whose body (`body`, standing for the text at
/// `body_span`) is read once per row with `params` replaced by that row's
/// cells, or `None` when any row fails closed.
#[allow(
    clippy::too_many_arguments,
    reason = "the callback/body spans and the rewritten body are one substitution input"
)]
fn substituted_case_assertions(
    text: &str,
    callback_span: std::ops::Range<usize>,
    body_span: std::ops::Range<usize>,
    body: &str,
    params: &[String],
    rows: &[Vec<String>],
    bindings: &TypeScriptAssertionBindings,
    returns_to_runner: bool,
) -> Option<Vec<TypeScriptAssertion>> {
    if has_unicode_space(body) {
        return None;
    }
    // #22013: an assertion that a guard on a row parameter governs does not
    // run for every row, so it is not read. The others keep their reading.
    let unguarded = super::table_row_guards::without_row_guarded_assertions(
        body,
        params,
        &bindings.assertion_names(),
    );
    let body = match &unguarded {
        Some(found) if found.keeps_an_assertion => found.text.as_str(),
        Some(_) => return None,
        None => body,
    };
    if params
        .iter()
        .any(|param| local_identifier_declared_in_test_body(body, param))
    {
        return None;
    }
    let mut assertions = Vec::new();
    for row in rows {
        let substituted = substitute_row(body, params, row)?;
        let callback_text = format!(
            "{}{}{}",
            text.get(callback_span.start..body_span.start)?,
            substituted,
            text.get(body_span.end..callback_span.end)?
        );
        let original_callback = text.get(callback_span.start..callback_span.end)?;
        assertions.extend(reparse_row_assertions(
            text,
            callback_span.start,
            &callback_text,
            original_callback,
            bindings,
            returns_to_runner,
        )?);
    }
    Some(assertions)
}

/// The second parameter of a Vitest `test.for` callback, which Vitest binds
/// to the running test's `TestContext` (#10760).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum ForTestContext {
    /// The callback declares no second parameter.
    Absent,
    /// A plain identifier: its `.skip()` / `.todo()` calls end the test.
    Named(String),
    /// Exactly `{ expect }`: the runner `expect` comes from the context.
    DestructuredExpect,
}

/// The context role of a `test.for` callback's second parameter, or `None`
/// for any other shape (a default, a rest element, other destructured
/// members, more than two parameters), which leaves the registration
/// disclosed rather than read.
pub(crate) fn for_test_context(callback: &oxc_ast::ast::Argument<'_>) -> Option<ForTestContext> {
    let params = match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => &arrow.params,
        oxc_ast::ast::Argument::FunctionExpression(function) => &function.params,
        _ => return None,
    };
    if params.rest.is_some() || params.items.len() > 2 {
        return None;
    }
    let Some(second) = params.items.get(1) else {
        return Some(ForTestContext::Absent);
    };
    if second.initializer.is_some() {
        return None;
    }
    match &second.pattern {
        oxc_ast::ast::BindingPattern::BindingIdentifier(ident) => {
            Some(ForTestContext::Named(ident.name.to_string()))
        }
        oxc_ast::ast::BindingPattern::ObjectPattern(object) => {
            let [property] = object.properties.as_slice() else {
                return None;
            };
            (object.rest.is_none()
                && !property.computed
                && property.key.static_name().as_deref() == Some("expect")
                && matches!(
                    &property.value,
                    oxc_ast::ast::BindingPattern::BindingIdentifier(ident)
                        if ident.name.as_str() == "expect"
                ))
            .then_some(ForTestContext::DestructuredExpect)
        }
        _ => None,
    }
}

/// The assertions of every row of an inline literal Vitest `test.for`
/// table (#10760), or `None` when the table or the row binding is not
/// resolvable.
///
/// Vitest hands each row to the callback WHOLE as its first argument (an
/// array row is not spread as `.each` spreads it), so the row binding is
/// read from the first parameter only:
///
/// - `([a, b]) => ...`: plain identifiers destructure an array row; the
///   element count must equal every row's length.
/// - `(n) => ...` over a table of literal scalars binds the scalar.
/// - `(row) => ...` over array rows reads only `row[<digit index>]`; any
///   other mention of `row` (a whole-row pass, a member, a write, a spaced
///   index) fails closed.
/// - `() => ...` reads the body once: no row value reaches it.
///
/// The second parameter is the `TestContext` and is decided by the caller
/// through [`for_test_context`]. Defaults, rest, holes, object rows and
/// non-literal tables fail closed.
pub(crate) fn for_table_row_assertions(
    call: &oxc_ast::ast::CallExpression<'_>,
    callback: &oxc_ast::ast::Argument<'_>,
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
) -> Option<Vec<TypeScriptAssertion>> {
    let Expression::CallExpression(for_call) = &call.callee else {
        return None;
    };
    let text: &str = source;
    if !text
        .get(call.span.start as usize..call.span.end as usize)
        .is_some_and(row_text_is_inert)
    {
        return None;
    }
    let [table] = for_call.arguments.as_slice() else {
        return None;
    };
    let table = table_array(table)?;
    let (params, callback_span, body_span) = match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => {
            (&arrow.params, arrow.span, arrow.body.span)
        }
        // A generator callback only builds an iterator: its body never runs.
        oxc_ast::ast::Argument::FunctionExpression(function) if !function.generator => (
            &function.params,
            function.span,
            function.body.as_ref()?.span,
        ),
        _ => return None,
    };
    if params.rest.is_some() || params.items.len() > 2 {
        return None;
    }
    let callback_span = callback_span.start as usize..callback_span.end as usize;
    let body_span = body_span.start as usize..body_span.end as usize;
    let body = text.get(body_span.clone())?;
    let Some(first) = params.items.first() else {
        // No row binding: every row runs the same body, so it is read once.
        // The table must still be a resolvable literal table.
        literal_array_rows(table, source).or_else(|| literal_scalar_rows(table, source))?;
        return substituted_case_assertions(
            text,
            callback_span,
            body_span,
            body,
            &[],
            &[Vec::new()],
            bindings,
            true,
        );
    };
    if first.initializer.is_some() {
        return None;
    }
    match &first.pattern {
        oxc_ast::ast::BindingPattern::ArrayPattern(pattern) => {
            if pattern.rest.is_some() {
                return None;
            }
            let mut names = Vec::new();
            for element in &pattern.elements {
                // A hole or a defaulted element is not a plain binding.
                let Some(oxc_ast::ast::BindingPattern::BindingIdentifier(ident)) = element.as_ref()
                else {
                    return None;
                };
                names.push(ident.name.to_string());
            }
            let rows = literal_array_rows(table, source)?;
            if rows.iter().any(|row| row.len() != names.len())
                || callback_writes_row(callback, |name| names.iter().any(|p| p == name))
            {
                return None;
            }
            substituted_case_assertions(
                text,
                callback_span,
                body_span,
                body,
                &names,
                &rows,
                bindings,
                true,
            )
        }
        oxc_ast::ast::BindingPattern::BindingIdentifier(ident) => {
            let name = ident.name.as_str();
            if local_identifier_declared_in_test_body(body, name)
                || callback_writes_row(callback, |p| p == name)
            {
                return None;
            }
            if let Some(rows) = literal_scalar_rows(table, source) {
                return substituted_case_assertions(
                    text,
                    callback_span,
                    body_span,
                    body,
                    &[name.to_string()],
                    &rows,
                    bindings,
                    true,
                );
            }
            let rows = literal_array_rows(table, source)?;
            let width = rows.first()?.len();
            if rows.iter().any(|row| row.len() != width) {
                return None;
            }
            let (rewritten, placeholders) = rewrite_indexed_row_reads(body, name, width)?;
            substituted_case_assertions(
                text,
                callback_span,
                body_span,
                &rewritten,
                &placeholders,
                &rows,
                bindings,
                true,
            )
        }
        _ => None,
    }
}

/// Prefix of the stand-in names an indexed row read is rewritten to.
const INDEXED_ROW_PLACEHOLDER: &str = "__ripr_for_row_";

/// `body` with every `row[<i>]` (no spaces, a decimal index below `width`)
/// replaced by a stand-in identifier, plus the stand-in for each index, or
/// `None` when `row` appears in code any other way (a whole-row read, a
/// member, a spaced or computed index) or the stand-in prefix already
/// occurs. Strings and comments are masked, so a quoted `row[0]` stays text.
fn rewrite_indexed_row_reads(body: &str, row: &str, width: usize) -> Option<(String, Vec<String>)> {
    if body.contains(INDEXED_ROW_PLACEHOLDER) {
        return None;
    }
    let masked = super::tests_extract::mask_comments_and_strings_text(body);
    let masked_bytes = masked.as_bytes();
    let mut out = String::with_capacity(body.len());
    let mut copied = 0;
    let mut from = 0;
    while let Some(rel) = masked.get(from..)?.find(row) {
        let at = from + rel;
        let end = at + row.len();
        from = end;
        let before = masked.get(..at)?.trim_end();
        // A spread (`...row`) reads the whole row: not an indexed read.
        if before.ends_with("...") {
            return None;
        }
        // A member name (`x.row`, `x?.row`, `x. row`) is not the row.
        let before_ok =
            (at == 0 || !is_identifier_part(masked_bytes[at - 1])) && !before.ends_with('.');
        let after_ok = masked_bytes
            .get(end)
            .is_none_or(|byte| !is_identifier_part(*byte));
        if !before_ok || !after_ok {
            continue;
        }
        let rest = masked.get(end..)?;
        let digits = rest.strip_prefix('[')?;
        let len = digits.bytes().take_while(u8::is_ascii_digit).count();
        if len == 0 || len > 3 || digits.as_bytes().get(len) != Some(&b']') {
            return None;
        }
        let index: usize = digits.get(..len)?.parse().ok()?;
        if index >= width {
            return None;
        }
        out.push_str(body.get(copied..at)?);
        out.push_str(INDEXED_ROW_PLACEHOLDER);
        out.push_str(&index.to_string());
        copied = end + 1 + len + 1;
        from = copied;
    }
    out.push_str(body.get(copied..)?);
    let placeholders = (0..width)
        .map(|index| format!("{INDEXED_ROW_PLACEHOLDER}{index}"))
        .collect();
    Some((out, placeholders))
}

/// The single-cell rows of an inline array of one-line literal scalars
/// (`test.for([1, 2, 3])`).
fn literal_scalar_rows(
    table: &oxc_ast::ast::ArrayExpression<'_>,
    source: &SourceText<'_>,
) -> Option<Vec<Vec<String>>> {
    if table.elements.is_empty() || table.elements.len() > MAX_TABLE_ROWS {
        return None;
    }
    let text: &str = source;
    let mut rows = Vec::new();
    for element in &table.elements {
        let cell = super::tests_extract::runtime_expression(element.as_expression()?);
        if !is_literal_cell(cell) {
            return None;
        }
        let span = cell.span();
        let cell_text = text.get(span.start as usize..span.end as usize)?;
        if cell_text.contains(['\n', '\r']) {
            return None;
        }
        rows.push(vec![cell_text.to_string()]);
    }
    Some(rows)
}

/// The array literal of a table argument. A type annotation on it
/// (`[...] as const`, `[...] as any[]`, `[...] satisfies Row[]`) and
/// parentheses are erased before the test runs, so they are looked through.
pub(crate) fn table_array<'b, 'a>(
    argument: &'b Argument<'a>,
) -> Option<&'b oxc_ast::ast::ArrayExpression<'a>> {
    match super::tests_extract::runtime_expression(argument.as_expression()?) {
        Expression::ArrayExpression(table) => Some(table),
        _ => None,
    }
}

/// The cell texts of `each(<array of arrays of literals>)`, or of
/// `each(<array of literals>)`, whose elements are each one argument.
fn literal_table_rows(
    each_call: &oxc_ast::ast::CallExpression<'_>,
    source: &SourceText<'_>,
) -> Option<Vec<Vec<String>>> {
    let [table] = each_call.arguments.as_slice() else {
        return None;
    };
    let table = table_array(table)?;
    literal_array_rows(table, source).or_else(|| literal_scalar_rows(table, source))
}

/// Expand flat string-array inputs only for the join-separator witness. The ordinary
/// table rule still refuses positional container cells. Reuse its callback guards,
/// including the single direct read of each container in a single expect statement.
pub(super) fn join_tuple_assertions(test: &TypeScriptTest) -> Vec<TypeScriptAssertion> {
    let [assertion] = test.assertions.as_slice() else {
        return Vec::new();
    };
    if assertion.oracle_kind != OracleKind::ExactValue
        || !assertion.has_dynamic_matcher_arg
        || !matches!(
            assertion.matcher.as_str(),
            "toBe" | "toEqual" | "toStrictEqual"
        )
        || !test.body_text.contains(".each")
    {
        return Vec::new();
    }
    let matcher = assertion.matcher.clone();
    parse_on_worker(&test.file, &test.body_text, move |file, text, allocator| {
        if !row_text_is_inert(text) {
            return None;
        }
        let expression = Parser::new(allocator, text, source_type_for(file)).parse_expression().ok()?;
        let Expression::CallExpression(call) = expression else {
            return None;
        };
        let Expression::CallExpression(each) = &call.callee else {
            return None;
        };
        let Expression::StaticMemberExpression(member) = &each.callee else {
            return None;
        };
        if member.property.name != "each" || each.optional || member.optional {
            return None;
        }
        let [table] = each.arguments.as_slice() else {
            return None;
        };
        let table = table_array(table)?;
        let [Argument::StringLiteral(_), callback] = call.arguments.as_slice() else {
            return None;
        };
        let source = SourceText::new(text);
        let rows = array_rows_with(table, &source, |cell| {
            is_literal_cell(cell) || matches!(cell, Expression::ArrayExpression(array)
                if array.elements.iter().all(|item| matches!(item.as_expression(), Some(Expression::StringLiteral(_)))))
        })?;
        let assertions = callback_case_assertions(
            callback, &rows, &source, &TypeScriptAssertionBindings::default(), true,
        )?;
        assertions.iter().all(|a| a.matcher == matcher).then_some(assertions)
    })
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// The cell texts of an inline array of arrays of one-line literals.
pub(crate) fn literal_array_rows(
    table: &oxc_ast::ast::ArrayExpression<'_>,
    source: &SourceText<'_>,
) -> Option<Vec<Vec<String>>> {
    array_rows_with(table, source, is_literal_cell)
}

fn array_rows_with(
    table: &oxc_ast::ast::ArrayExpression<'_>,
    source: &SourceText<'_>,
    accepts: impl Fn(&Expression<'_>) -> bool,
) -> Option<Vec<Vec<String>>> {
    if table.elements.is_empty() || table.elements.len() > MAX_TABLE_ROWS {
        return None;
    }
    let text: &str = source;
    let mut rows = Vec::new();
    for element in &table.elements {
        let row = super::tests_extract::runtime_expression(element.as_expression()?);
        let Expression::ArrayExpression(row) = row else {
            return None;
        };
        let mut cells = Vec::new();
        for cell in &row.elements {
            let cell = super::tests_extract::runtime_expression(cell.as_expression()?);
            if !accepts(cell) {
                return None;
            }
            let span = cell.span();
            let cell_text = text.get(span.start as usize..span.end as usize)?;
            if cell_text.contains(['\n', '\r']) {
                return None;
            }
            cells.push(cell_text.to_string());
        }
        rows.push(cells);
    }
    Some(rows)
}

pub(crate) fn is_literal_cell(cell: &Expression<'_>) -> bool {
    match cell {
        Expression::NumericLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::BigIntLiteral(_) => true,
        Expression::Identifier(ident) => ident.name == "undefined",
        Expression::UnaryExpression(unary) => {
            matches!(
                unary.operator,
                oxc_ast::ast::UnaryOperator::UnaryNegation | oxc_ast::ast::UnaryOperator::UnaryPlus
            ) && matches!(unary.argument, Expression::NumericLiteral(_))
        }
        _ => false,
    }
}

/// Plain identifier parameter names, the callback span and its body span.
fn plain_callback_parameters(
    callback: &oxc_ast::ast::Argument<'_>,
) -> Option<(Vec<String>, std::ops::Range<usize>, std::ops::Range<usize>)> {
    let (params, callback_span, body_span) = match callback {
        oxc_ast::ast::Argument::ArrowFunctionExpression(arrow) => {
            (&arrow.params, arrow.span, arrow.body.span)
        }
        oxc_ast::ast::Argument::FunctionExpression(function) => (
            &function.params,
            function.span,
            function.body.as_ref()?.span,
        ),
        _ => return None,
    };
    if params.rest.is_some() || params.items.is_empty() {
        return None;
    }
    let mut names = Vec::new();
    for param in &params.items {
        let oxc_ast::ast::BindingPattern::BindingIdentifier(ident) = &param.pattern else {
            return None;
        };
        if param.initializer.is_some() {
            return None;
        }
        names.push(ident.name.to_string());
    }
    Some((
        names,
        callback_span.start as usize..callback_span.end as usize,
        body_span.start as usize..body_span.end as usize,
    ))
}

const BINDING_KEYWORDS: [&str; 6] = ["const", "let", "var", "catch", "function", "class"];

/// Whether `body` holds a space outside ASCII (`U+00A0`, `U+2028`, a byte
/// order mark). The row scanners read every byte outside ASCII as part of a
/// name, so such a space would hide the parameter beside it: fail closed.
pub(crate) fn has_unicode_space(body: &str) -> bool {
    body.chars()
        .any(|ch| !ch.is_ascii() && (ch.is_whitespace() || ch == '\u{feff}'))
}

/// The body with every read of a parameter replaced by its row cell, or
/// `None` when any occurrence is not a plain read (see the module docs).
pub(crate) fn substitute_row(body: &str, params: &[String], row: &[String]) -> Option<String> {
    substitute_row_with(body, params, row, false)
}

/// [`substitute_row`], optionally accepting a spread of a container cell
/// (`f(...cell)`): only the destructured object-row route does. A scalar
/// local is a copy of its cell; a container local references the row's array
/// or object and is safe only because the callback is one `expect(..)`
/// statement that reads the local at most once as a direct argument.
pub(crate) fn substitute_row_with(
    body: &str,
    params: &[String],
    row: &[String],
    allow_container_spread: bool,
) -> Option<String> {
    let bytes = body.as_bytes();
    let mut out = String::with_capacity(body.len());
    let mut brackets: Vec<u8> = Vec::new();
    let mut opens: Vec<usize> = Vec::new();
    let mut container_seen: Vec<usize> = Vec::new();
    let mut idx = 0;
    let mut copied = 0;
    while idx < bytes.len() {
        let byte = bytes[idx];
        match byte {
            b'/' => match bytes.get(idx + 1) {
                Some(b'/') => idx = body[idx..].find('\n').map_or(bytes.len(), |end| idx + end),
                Some(b'*') => idx += 2 + body.get(idx + 2..)?.find("*/")? + 2,
                // A regular expression or a division: neither is lexed.
                _ => return None,
            },
            b'"' | b'\'' | b'`' => idx = skip_quoted(bytes, idx)?,
            b'(' | b'[' | b'{' => {
                brackets.push(byte);
                opens.push(idx);
                idx += 1;
            }
            b')' | b']' | b'}' => {
                brackets.pop();
                opens.pop();
                idx += 1;
            }
            _ if is_identifier_start(byte) => {
                let end = idx
                    + bytes[idx..]
                        .iter()
                        .take_while(|byte| is_identifier_part(**byte))
                        .count();
                let token = &body[idx..end];
                if token == "function" {
                    return None;
                }
                if let Some(position) = params.iter().position(|param| param == token) {
                    let cell = row.get(position)?;
                    // A container cell is read only as a bare value
                    // (argument or element), never through a further
                    // member that could mutate the shared row.
                    let container = cell.starts_with(['[', '{']);
                    // (see `container_read_is_direct`: one direct read only)
                    if !plain_read_with(
                        body,
                        idx,
                        end,
                        brackets.last().copied(),
                        container && allow_container_spread,
                    ) || (container
                        && (container_seen.contains(&position)
                            || !super::object_rows::single_expect_statement(body)
                            || !super::object_rows::container_read_is_direct(
                                body,
                                idx,
                                end,
                                opens.last().copied(),
                            )))
                    {
                        return None;
                    }
                    if container {
                        container_seen.push(position);
                    }
                    out.push_str(&body[copied..idx]);
                    out.push_str(cell);
                    copied = end;
                }
                idx = end;
            }
            _ if byte.is_ascii_digit() => {
                idx += bytes[idx..]
                    .iter()
                    .take_while(|byte| is_identifier_part(**byte) || **byte == b'.')
                    .count();
            }
            _ => idx += 1,
        }
    }
    out.push_str(&body[copied..]);
    Some(out)
}

/// The offset after a quoted string or a substitution-free template that
/// starts at `start`; `None` for an unterminated one or a `${` substitution.
pub(crate) fn skip_quoted(bytes: &[u8], start: usize) -> Option<usize> {
    let quote = bytes[start];
    let mut idx = start + 1;
    while idx < bytes.len() {
        match bytes[idx] {
            b'\\' => idx += 2,
            b'$' if quote == b'`' && bytes.get(idx + 1) == Some(&b'{') => return None,
            byte if byte == quote => return Some(idx + 1),
            b'\n' if quote != b'`' => return None,
            _ => idx += 1,
        }
    }
    None
}

/// A parameter occurrence at `start..end` is a plain read: inside `(` or
/// `[`, not a member name, not an object key, not assigned, not an arrow
/// parameter and not a declaration.
/// Optionally accepting a spread (`f(...cell)`): only a container cell,
/// whose spread reads the same elements as the literal.
pub(crate) fn plain_read_with(
    body: &str,
    start: usize,
    end: usize,
    innermost: Option<u8>,
    allow_spread: bool,
) -> bool {
    if !matches!(innermost, Some(b'(' | b'[')) {
        return false;
    }
    let before = body[..start].trim_end();
    if before.ends_with("...") {
        if !allow_spread {
            return false;
        }
    } else if before.ends_with('.') {
        return false;
    }
    let previous_word = before
        .trim_end_matches(['(', '[', ' ', '\t', '\n', '\r', ','])
        .rsplit(|ch: char| !(crate::analysis::is_name_letter(ch) || ch == '_' || ch == '$'))
        .next()
        .unwrap_or_default();
    if BINDING_KEYWORDS.contains(&previous_word) {
        return false;
    }
    let after = body[end..].trim_start();
    if after.starts_with(':')
        || after.starts_with("=>")
        || after.starts_with("++")
        || after.starts_with("--")
    {
        return false;
    }
    if after.starts_with('=') && !after.starts_with("==") {
        return false;
    }
    // Compound assignment (`+=`, `??=`, ...).
    let operator: String = after
        .chars()
        .take_while(|ch| "+-*/%&|^<>?!".contains(*ch))
        .collect();
    if !operator.is_empty()
        && after[operator.len()..].starts_with('=')
        && !after[operator.len()..].starts_with("==")
        && !matches!(operator.as_str(), "<" | ">" | "!")
    {
        return false;
    }
    if before.ends_with("++") || before.ends_with("--") {
        return false;
    }
    // An arrow parameter list: `(a, points) =>`.
    if innermost == Some(b'(') && arrow_parameter_list_follows(after) {
        return false;
    }
    true
}

/// `true` when `after` (the text following an identifier inside `(`) closes
/// a parameter list of identifiers and commas that an `=>` follows.
fn arrow_parameter_list_follows(after: &str) -> bool {
    let rest = after.trim_start_matches(|ch: char| {
        crate::analysis::is_name_letter(ch)
            || ch == '_'
            || ch == '$'
            || ch == ','
            || ch.is_whitespace()
    });
    rest.strip_prefix(')')
        .is_some_and(|rest| rest.trim_start().starts_with("=>"))
}

fn is_identifier_start(byte: u8) -> bool {
    (byte.is_ascii_alphabetic() || !byte.is_ascii()) || byte == b'_' || byte == b'$'
}

fn is_identifier_part(byte: u8) -> bool {
    is_identifier_start(byte) || byte.is_ascii_digit()
}

/// #17978: the callback body of an inline literal `test.each` / `it.each`
/// registration, once per row with the row's literals in place of the
/// callback's parameters. `registration` is the whole registration text,
/// `root.each(<array of literal arrays>)(<string title>, <callback>)` and
/// nothing else. The same fail-closed rules as [`table_row_assertions`]
/// apply (see the module documentation); `None` for every other text,
/// including a registration with a timeout or any third argument.
pub(crate) fn each_row_bodies(registration: &str) -> Option<Vec<String>> {
    if !row_text_is_inert(registration) {
        return None;
    }
    for source_type in [SourceType::ts(), SourceType::tsx()] {
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, registration, source_type).parse();
        if !ret.errors.is_empty() {
            continue;
        }
        let [Statement::ExpressionStatement(statement)] = ret.program.body.as_slice() else {
            return None;
        };
        let Expression::CallExpression(call) = &statement.expression else {
            return None;
        };
        let Expression::CallExpression(each_call) = &call.callee else {
            return None;
        };
        let Expression::StaticMemberExpression(member) = &each_call.callee else {
            return None;
        };
        if member.property.name != "each" || !matches!(member.object, Expression::Identifier(_)) {
            return None;
        }
        let [oxc_ast::ast::Argument::StringLiteral(_), callback] = call.arguments.as_slice() else {
            return None;
        };
        if matches!(callback, oxc_ast::ast::Argument::FunctionExpression(function) if function.generator)
        {
            return None;
        }
        let source = SourceText::new(registration);
        let rows = literal_table_rows(each_call, &source).or_else(|| {
            let [Argument::ArrayExpression(table)] = each_call.arguments.as_slice() else {
                return None;
            };
            literal_scalar_rows(table, &source)
        })?;
        let (params, _, body_span) = plain_callback_parameters(callback)?;
        if rows.iter().any(|row| row.len() != params.len())
            || callback_writes_row(callback, |name| params.iter().any(|p| p == name))
        {
            return None;
        }
        let body = registration.get(body_span)?;
        if has_unicode_space(body)
            || super::table_row_guards::row_guard_governs_an_assertion(body, &params)
            || params
                .iter()
                .any(|param| local_identifier_declared_in_test_body(body, param))
        {
            return None;
        }
        return rows
            .iter()
            .map(|row| substitute_row(body, &params, row))
            .collect();
    }
    None
}

/// Re-parse one row's callback in place so assertion lines stay the
/// original lines: every byte before the callback becomes a space (newlines
/// kept) with `(` just before it, then the callback text and `);`.
pub(crate) fn reparse_row_assertions(
    original: &str,
    callback_start: usize,
    callback_text: &str,
    original_callback: &str,
    bindings: &TypeScriptAssertionBindings,
    returns_to_runner: bool,
) -> Option<Vec<TypeScriptAssertion>> {
    let mut assertions = parse_row_callback_assertions(
        original,
        callback_start,
        callback_text,
        bindings,
        returns_to_runner,
    )?;
    let original_assertions = parse_row_callback_assertions(
        original,
        callback_start,
        original_callback,
        bindings,
        returns_to_runner,
    )?;
    if assertions.len() == original_assertions.len() {
        for (assertion, source) in assertions.iter_mut().zip(original_assertions.iter()) {
            carry_row_observed_offsets(assertion, source);
        }
    } else {
        // Optional-parameter tables substitute one `if` / `else` arm at a time,
        // so the rewritten callback can hold fewer assertions than the source.
        for assertion in &mut assertions {
            let source = original_assertions
                .iter()
                .find(|other| other.line == assertion.line)?;
            carry_row_observed_offsets(assertion, source);
        }
    }
    Some(assertions)
}

fn carry_row_observed_offsets(assertion: &mut TypeScriptAssertion, source: &TypeScriptAssertion) {
    assertion.observed_start = source.observed_start;
    assertion.observed_file_len = source
        .observed_expression
        .as_ref()
        .map(|expression| expression.len() as u32);
}

fn parse_row_callback_assertions(
    original: &str,
    callback_start: usize,
    callback_text: &str,
    bindings: &TypeScriptAssertionBindings,
    returns_to_runner: bool,
) -> Option<Vec<TypeScriptAssertion>> {
    let prefix = original.get(..callback_start)?;
    if callback_start == 0 || prefix.ends_with('\n') || prefix.ends_with('\r') {
        return None;
    }
    let mut synthesized: String = prefix
        .bytes()
        .map(|byte| if byte == b'\n' { '\n' } else { ' ' })
        .collect();
    synthesized.pop();
    synthesized.push('(');
    synthesized.push_str(callback_text);
    synthesized.push_str(");");
    for source_type in [SourceType::ts(), SourceType::tsx()] {
        let allocator = Allocator::default();
        let ret = Parser::new(&allocator, &synthesized, source_type).parse();
        if !ret.errors.is_empty() {
            continue;
        }
        let [Statement::ExpressionStatement(statement)] = ret.program.body.as_slice() else {
            return None;
        };
        let (statements, expression_body) = match statement.expression.get_inner_expression() {
            Expression::ArrowFunctionExpression(arrow) => {
                (&arrow.body.statements, arrow.expression)
            }
            Expression::FunctionExpression(function) => {
                (&function.body.as_ref()?.statements, false)
            }
            _ => return None,
        };
        let mut assertions = collect_callback_assertions(
            statements,
            &SourceText::new(&synthesized),
            None,
            bindings,
            returns_to_runner,
            // A discarded callback result (`forEach`) leaves an
            // expression-bodied assertion floating.
            expression_body && returns_to_runner,
        );
        // The callback starts at the same byte offset in the file and in the
        // synthesized wrap, so these observed offsets are file offsets.
        for assertion in &mut assertions {
            assertion.observed_start = match (
                assertion.observed_start,
                assertion.observed_expression.as_deref(),
            ) {
                (Some(start), Some(observed)) if (start as usize) >= callback_start => {
                    let start = start as usize;
                    (original
                        .get(start..)
                        .is_some_and(|file| file.starts_with(observed))
                        && synthesized
                            .get(start..)
                            .is_some_and(|masked| masked.starts_with(observed)))
                    .then_some(start as u32)
                }
                _ => None,
            };
        }
        return Some(assertions);
    }
    None
}

#[cfg(test)]
mod tests;
