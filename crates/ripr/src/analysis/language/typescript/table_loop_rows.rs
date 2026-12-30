//! A `for (const [a, b] of rows)` loop over a test-local literal table as
//! concrete cases (RIPR-SPEC-0243 rule 11, amended for #9533).
//!
//! `const rows: Array<[number, boolean]> = [[4999, false], [5000, true]];
//! for (const [cents, want] of rows) { assert.equal(f(cents), want); }`
//! runs the body once per row, so it is read as the body with the names
//! replaced by that row's literals, exactly as `it.each` rows are.
//!
//! An empty table (`const rows: Array<[number, number]> = []`) runs the body
//! no times, so the loop is read as holding no assertions (#9683).
//!
//! Fail-closed: anything else keeps the loop's own assertions. The table
//! `const` must be a top-level binding the test mentions only in its
//! declaration and in this loop (a `rows.push(...)` or a second read could
//! change what the loop sees), every row must be an array of one-line
//! literals as long as the destructuring pattern, and the loop body must be
//! a block with no `break`, `continue`, `return` or `throw`, which could end
//! the loop before a row runs, and no branch or inner loop (`if`, `switch`,
//! `while`, `?:`, `&&`, `||`), because a substituted row would then credit an
//! assertion that its own literals never reach.

use super::*;

/// Whether a loop body block holds control flow the row substitution cannot
/// linearize. Parsed blocks are judged on their syntax tree (#12572); text
/// that does not parse keeps the raw-word backstop.
/// Whether a callback or loop body holds control flow row substitution cannot
/// linearize (`if`, `?:`, `&&`/`||`, early exit, inner loops). Shared with
/// inline `test.each` / `it.each` row reading (#22013, #9533).
pub(crate) fn callback_body_has_disallowed_control_flow(body: &str) -> bool {
    match loop_block_disallowed_on_parse(body) {
        Some(found) => found,
        None => loop_block_disallowed_raw_fallback(body),
    }
}

/// Whether a callback body guards on one of the plain row parameters (`if (q
/// > 10)`, ternary/`&&`/`||` tests on `q`, and the like). Unconditional
/// `return expect(...)` and expression-bodied arrows without such a guard stay
/// substitutable (#22013); this is narrower than
/// [`callback_body_has_disallowed_control_flow`], which loop tables keep for
/// every `if` / early exit.
pub(crate) fn substitution_body_guards_on_row_parameter(body: &str, params: &[String]) -> bool {
    if params.is_empty() {
        return false;
    }
    let names: std::collections::HashSet<String> = params.iter().cloned().collect();
    if body.trim().starts_with('{') {
        substitution_block_guards_on_row_parameter(body, &names)
    } else {
        substitution_expression_guards_on_row_parameter(body, &names)
    }
}

fn substitution_block_guards_on_row_parameter(
    body: &str,
    params: &std::collections::HashSet<String>,
) -> bool {
    let wrapped = format!("async function __ripr_each_body() {body}");
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &wrapped, oxc_span::SourceType::ts()).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return false;
    }
    let Some(oxc_ast::ast::Statement::FunctionDeclaration(function)) = parsed.program.body.first()
    else {
        return false;
    };
    let Some(block_body) = function.body.as_ref() else {
        return false;
    };
    let mut finder = RowParameterGuardFinder {
        params,
        found: false,
    };
    for stmt in &block_body.statements {
        oxc_ast_visit::Visit::visit_statement(&mut finder, stmt);
    }
    finder.found
}

fn substitution_expression_guards_on_row_parameter(
    body: &str,
    params: &std::collections::HashSet<String>,
) -> bool {
    let wrapped = format!("async function __ripr_each_body() {{ return {body}; }}");
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &wrapped, oxc_span::SourceType::ts()).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return false;
    }
    let Some(oxc_ast::ast::Statement::FunctionDeclaration(function)) = parsed.program.body.first()
    else {
        return false;
    };
    let Some(body) = function.body.as_ref() else {
        return false;
    };
    let [oxc_ast::ast::Statement::ReturnStatement(ret)] = body.statements.as_slice() else {
        return false;
    };
    let Some(expr) = ret.argument.as_ref() else {
        return false;
    };
    let mut finder = RowParameterGuardFinder {
        params,
        found: false,
    };
    oxc_ast_visit::Visit::visit_expression(&mut finder, expr);
    finder.found
}

struct RowParameterGuardFinder<'a> {
    params: &'a std::collections::HashSet<String>,
    found: bool,
}

impl<'a> RowParameterGuardFinder<'a> {
    fn condition_references_row_parameter(&mut self, expr: &Expression<'_>) {
        let mut refs = RowParameterRefFinder {
            params: self.params,
            found: false,
        };
        oxc_ast_visit::Visit::visit_expression(&mut refs, expr);
        if refs.found {
            self.found = true;
        }
    }
}

struct RowParameterRefFinder<'a> {
    params: &'a std::collections::HashSet<String>,
    found: bool,
}

impl<'a> oxc_ast_visit::Visit<'a> for RowParameterRefFinder<'a> {
    fn visit_identifier_reference(&mut self, name: &oxc_ast::ast::IdentifierReference<'a>) {
        if self.params.contains(name.name.as_str()) {
            self.found = true;
        }
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for RowParameterGuardFinder<'a> {
    fn visit_if_statement(&mut self, stmt: &oxc_ast::ast::IfStatement<'a>) {
        self.condition_references_row_parameter(&stmt.test);
        oxc_ast_visit::walk::walk_if_statement(self, stmt);
    }

    fn visit_switch_statement(&mut self, stmt: &oxc_ast::ast::SwitchStatement<'a>) {
        self.condition_references_row_parameter(&stmt.discriminant);
        oxc_ast_visit::walk::walk_switch_statement(self, stmt);
    }

    fn visit_while_statement(&mut self, stmt: &oxc_ast::ast::WhileStatement<'a>) {
        self.condition_references_row_parameter(&stmt.test);
        oxc_ast_visit::walk::walk_while_statement(self, stmt);
    }

    fn visit_do_while_statement(&mut self, stmt: &oxc_ast::ast::DoWhileStatement<'a>) {
        self.condition_references_row_parameter(&stmt.test);
        oxc_ast_visit::walk::walk_do_while_statement(self, stmt);
    }

    fn visit_for_statement(&mut self, stmt: &oxc_ast::ast::ForStatement<'a>) {
        if let Some(test) = &stmt.test {
            self.condition_references_row_parameter(test);
        }
        oxc_ast_visit::walk::walk_for_statement(self, stmt);
    }

    fn visit_conditional_expression(&mut self, expr: &oxc_ast::ast::ConditionalExpression<'a>) {
        self.condition_references_row_parameter(&expr.test);
        oxc_ast_visit::walk::walk_conditional_expression(self, expr);
    }

    fn visit_logical_expression(&mut self, expr: &oxc_ast::ast::LogicalExpression<'a>) {
        if matches!(
            expr.operator,
            oxc_ast::ast::LogicalOperator::And
                | oxc_ast::ast::LogicalOperator::Or
                | oxc_ast::ast::LogicalOperator::Coalesce
        ) {
            self.condition_references_row_parameter(&expr.left);
        }
        oxc_ast_visit::walk::walk_logical_expression(self, expr);
    }
}

fn loop_block_disallowed_on_parse(body: &str) -> Option<bool> {
    // `async` so a loop that awaits inside an async test still parses (#12572).
    let wrapped = format!("async function __ripr_loop_body() {body}");
    let allocator = oxc_allocator::Allocator::default();
    let parsed = oxc_parser::Parser::new(&allocator, &wrapped, oxc_span::SourceType::ts()).parse();
    if parsed.panicked || !parsed.errors.is_empty() {
        return None;
    }
    let oxc_ast::ast::Statement::FunctionDeclaration(function) = parsed.program.body.first()?
    else {
        return None;
    };
    let block_body = function.body.as_ref()?;
    let mut finder = LoopBodyControlFlowFinder(false);
    for stmt in &block_body.statements {
        oxc_ast_visit::Visit::visit_statement(&mut finder, stmt);
    }
    Some(finder.0)
}

fn loop_block_disallowed_raw_fallback(body: &str) -> bool {
    body.split(|c: char| !(c.is_alphanumeric() || c == '_' || c == '$'))
        .any(|word| {
            matches!(
                word,
                "break"
                    | "continue"
                    | "return"
                    | "throw"
                    | "if"
                    | "else"
                    | "switch"
                    | "case"
                    | "default"
                    | "while"
                    | "do"
                    | "for"
                    | "try"
                    | "with"
            )
        })
        || body.contains(['?'])
        || body.contains("&&")
        || body.contains("||")
}

struct LoopBodyControlFlowFinder(bool);

impl<'a> oxc_ast_visit::Visit<'a> for LoopBodyControlFlowFinder {
    fn visit_break_statement(&mut self, _it: &oxc_ast::ast::BreakStatement) {
        self.0 = true;
    }
    fn visit_continue_statement(&mut self, _it: &oxc_ast::ast::ContinueStatement) {
        self.0 = true;
    }
    fn visit_return_statement(&mut self, _it: &oxc_ast::ast::ReturnStatement) {
        self.0 = true;
    }
    fn visit_throw_statement(&mut self, _it: &oxc_ast::ast::ThrowStatement) {
        self.0 = true;
    }
    fn visit_if_statement(&mut self, _it: &oxc_ast::ast::IfStatement) {
        self.0 = true;
    }
    fn visit_switch_statement(&mut self, _it: &oxc_ast::ast::SwitchStatement) {
        self.0 = true;
    }
    fn visit_while_statement(&mut self, _it: &oxc_ast::ast::WhileStatement) {
        self.0 = true;
    }
    fn visit_do_while_statement(&mut self, _it: &oxc_ast::ast::DoWhileStatement) {
        self.0 = true;
    }
    fn visit_for_statement(&mut self, _it: &oxc_ast::ast::ForStatement) {
        self.0 = true;
    }
    fn visit_for_in_statement(&mut self, _it: &oxc_ast::ast::ForInStatement) {
        self.0 = true;
    }
    fn visit_for_of_statement(&mut self, _it: &oxc_ast::ast::ForOfStatement) {
        self.0 = true;
    }
    fn visit_try_statement(&mut self, _it: &oxc_ast::ast::TryStatement) {
        self.0 = true;
    }
    fn visit_with_statement(&mut self, _it: &oxc_ast::ast::WithStatement) {
        self.0 = true;
    }
    fn visit_conditional_expression(&mut self, _it: &oxc_ast::ast::ConditionalExpression) {
        self.0 = true;
    }
    /// Optional chaining (`a?.b`) can skip the rest of the chain, as the raw
    /// fallback's `?` check already assumes.
    fn visit_chain_expression(&mut self, _it: &oxc_ast::ast::ChainExpression<'a>) {
        self.0 = true;
    }
    fn visit_logical_expression(&mut self, it: &oxc_ast::ast::LogicalExpression) {
        // `??` short-circuits like `&&`/`||`; the raw fallback refuses all
        // three through its `?`, `&&` and `||` checks.
        if matches!(
            it.operator,
            oxc_ast::ast::LogicalOperator::And
                | oxc_ast::ast::LogicalOperator::Or
                | oxc_ast::ast::LogicalOperator::Coalesce
        ) {
            self.0 = true;
        }
        oxc_ast_visit::Visit::visit_expression(self, &it.left);
        oxc_ast_visit::Visit::visit_expression(self, &it.right);
    }
}

/// A top-level `const` holding an inline literal table.
#[derive(Clone, Debug)]
pub(crate) struct TableConst {
    name: String,
    rows: Vec<Vec<String>>,
    declared_end: u32,
}

/// The test body's top-level `const <name> = [[...], ...]` tables whose
/// name appears nowhere else but one other place (the loop that reads it).
pub(crate) fn table_loop_consts(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &SourceText<'_>,
) -> Vec<TableConst> {
    let (Some(first), Some(last)) = (statements.first(), statements.last()) else {
        return Vec::new();
    };
    let text: &str = source;
    let Some(body_text) = text.get(first.span().start as usize..last.span().end as usize) else {
        return Vec::new();
    };
    if super::table_rows::statement_list_has_dynamic_code(body_text) {
        return Vec::new();
    }
    let mut declared: Vec<String> = Vec::new();
    let mut tables = Vec::new();
    for stmt in statements {
        match stmt {
            Statement::VariableDeclaration(declaration) => {
                for declarator in &declaration.declarations {
                    declared.extend(
                        declarator
                            .id
                            .get_binding_identifiers()
                            .iter()
                            .map(|ident| ident.name.to_string()),
                    );
                    if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const {
                        continue;
                    }
                    let oxc_ast::ast::BindingPattern::BindingIdentifier(id) = &declarator.id else {
                        continue;
                    };
                    let Some(Expression::ArrayExpression(array)) = declarator
                        .init
                        .as_ref()
                        .map(Expression::get_inner_expression)
                    else {
                        continue;
                    };
                    // An empty table runs the loop body zero times: the loop
                    // contributes no assertions rather than keeping its own.
                    let rows = if array.elements.is_empty() {
                        Vec::new()
                    } else if let Some(rows) = literal_array_rows(array, source) {
                        rows
                    } else {
                        continue;
                    };
                    tables.push(TableConst {
                        name: id.name.to_string(),
                        rows,
                        declared_end: declaration.span.end,
                    });
                }
            }
            Statement::FunctionDeclaration(function) => {
                declared.extend(function.id.as_ref().map(|id| id.name.to_string()));
            }
            Statement::ClassDeclaration(class) => {
                declared.extend(class.id.as_ref().map(|id| id.name.to_string()));
            }
            _ => {}
        }
    }
    tables.retain(|table| {
        declared.iter().filter(|name| **name == table.name).count() == 1
            && identifier_mentions(statements, &table.name) == 2
    });
    tables
}

/// Whether `word` occurs in the code of `text` (outside comments and strings)
/// as a whole identifier.
fn contains_code_word(text: &str, word: &str) -> bool {
    let masked = super::tests_extract::mask_comments_and_strings_text(text);
    let is_ident = |ch: char| ch.is_alphanumeric() || ch == '_' || ch == '$';
    masked.match_indices(word).any(|(at, _)| {
        !masked[..at].chars().next_back().is_some_and(is_ident)
            && !masked[at + word.len()..]
                .chars()
                .next()
                .is_some_and(is_ident)
    })
}

/// How many times the statements name `name` as a binding or a reference.
/// A quoted word (`"no eval with rows"`) or a property key is not the table,
/// so only syntax-tree identifiers count; a template interpolation
/// (`${rows.pop()}`) is a reference and still counts (#12572).
fn identifier_mentions(statements: &oxc_allocator::Vec<'_, Statement<'_>>, name: &str) -> usize {
    struct Mentions<'n> {
        name: &'n str,
        count: usize,
    }
    impl<'a> oxc_ast_visit::Visit<'a> for Mentions<'_> {
        fn visit_identifier_reference(&mut self, it: &oxc_ast::ast::IdentifierReference<'a>) {
            self.count += usize::from(it.name.as_str() == self.name);
        }
        fn visit_binding_identifier(&mut self, it: &oxc_ast::ast::BindingIdentifier<'a>) {
            self.count += usize::from(it.name.as_str() == self.name);
        }
    }
    let mut mentions = Mentions { name, count: 0 };
    for stmt in statements {
        oxc_ast_visit::Visit::visit_statement(&mut mentions, stmt);
    }
    mentions.count
}

/// The assertions of a `for (const [a, b] of <table const>)` loop read once
/// per row, or `None` when the loop is not that shape (see the module docs).
pub(crate) fn table_loop_assertions(
    for_of: &oxc_ast::ast::ForOfStatement<'_>,
    source: &SourceText<'_>,
    bindings: &TypeScriptAssertionBindings,
    returns_to_runner: bool,
    tables: &[TableConst],
) -> Option<Vec<TypeScriptAssertion>> {
    if for_of.r#await {
        return None;
    }
    let oxc_ast::ast::ForStatementLeft::VariableDeclaration(declaration) = &for_of.left else {
        return None;
    };
    if declaration.kind != oxc_ast::ast::VariableDeclarationKind::Const {
        return None;
    }
    let [declarator] = declaration.declarations.as_slice() else {
        return None;
    };
    let oxc_ast::ast::BindingPattern::ArrayPattern(pattern) = &declarator.id else {
        return None;
    };
    if pattern.rest.is_some() || pattern.elements.is_empty() {
        return None;
    }
    let mut params = Vec::new();
    for element in &pattern.elements {
        // A defaulted element is an assignment pattern, not a plain binding.
        let Some(oxc_ast::ast::BindingPattern::BindingIdentifier(ident)) = element.as_ref() else {
            return None;
        };
        // The substitution scanner reads ASCII identifiers only.
        if !ident.name.is_ascii() {
            return None;
        }
        params.push(ident.name.to_string());
    }
    let Expression::Identifier(table_name) = for_of.right.get_inner_expression() else {
        return None;
    };
    let table = tables
        .iter()
        .find(|table| table.name == table_name.name.as_str())
        .filter(|table| table.declared_end <= for_of.span.start)?;
    if table.rows.iter().any(|row| row.len() != params.len()) {
        return None;
    }
    let Statement::BlockStatement(block) = &for_of.body else {
        return None;
    };
    let text: &str = source;
    let body = text.get(block.span.start as usize..block.span.end as usize)?;
    if !body.is_ascii()
        || !super::table_rows::block_text_is_inert(body)
        || callback_body_has_disallowed_control_flow(body)
        || params
            .iter()
            .any(|param| local_identifier_declared_in_test_body(body, param))
    {
        return None;
    }
    let mut assertions = Vec::new();
    for row in &table.rows {
        let substituted = substitute_row(body, &params, row)?;
        // A loop that awaits inside an async test only parses in an async
        // wrapper; a body with no `await` keeps the plain one (#12572).
        let wrapper = if contains_code_word(&substituted, "await") {
            "async () =>"
        } else {
            "() =>"
        };
        assertions.extend(reparse_row_assertions(
            text,
            block.span.start as usize,
            &format!("{wrapper} {substituted}"),
            bindings,
            returns_to_runner,
        )?);
    }
    Some(assertions)
}
