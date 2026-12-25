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
fn loop_block_has_disallowed_control_flow(body: &str) -> bool {
    match loop_block_disallowed_on_parse(body) {
        Some(found) => found,
        None => loop_block_disallowed_raw_fallback(body),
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
    // `for (const n of [0, 1])` binds each plain value to its one name.
    let whole_row = [Some(&declarator.id)];
    let names: Vec<_> = match &declarator.id {
        oxc_ast::ast::BindingPattern::ArrayPattern(pattern)
            if pattern.rest.is_none() && !pattern.elements.is_empty() =>
        {
            pattern.elements.iter().map(Option::as_ref).collect()
        }
        oxc_ast::ast::BindingPattern::BindingIdentifier(_) => whole_row.to_vec(),
        _ => return None,
    };
    let takes_apart = matches!(declarator.id, oxc_ast::ast::BindingPattern::ArrayPattern(_));
    let mut params = Vec::new();
    for element in names {
        // A defaulted element is an assignment pattern, not a plain binding.
        let Some(oxc_ast::ast::BindingPattern::BindingIdentifier(ident)) = element else {
            return None;
        };
        // The substitution scanner reads ASCII identifiers only.
        if !ident.name.is_ascii() {
            return None;
        }
        params.push(ident.name.to_string());
    }
    let read_rows = |table: &oxc_ast::ast::ArrayExpression<'_>| {
        if takes_apart {
            literal_array_rows(table, source)
        } else {
            literal_scalar_rows(table, source)
        }
    };
    let rows = match for_of.right.get_inner_expression() {
        Expression::ArrayExpression(table) => read_rows(table)?,
        Expression::Identifier(name) => {
            use super::table_constants::TableConstantRows;
            let declared_here = tables
                .iter()
                .find(|table| takes_apart && table.name == name.name.as_str())
                .filter(|table| table.declared_end <= for_of.span.start)
                .map(|table| table.rows.clone());
            match (
                declared_here,
                bindings.table_constant(&for_of.right),
                takes_apart,
            ) {
                (Some(rows), _, _) => rows,
                (None, Some(TableConstantRows::Cells(rows)), true)
                | (None, Some(TableConstantRows::Values(rows)), false) => rows.clone(),
                _ => return None,
            }
        }
        _ => return None,
    };
    if rows.iter().any(|row| row.len() != params.len()) {
        return None;
    }
    let Statement::BlockStatement(block) = &for_of.body else {
        return None;
    };
    let text: &str = source;
    let body = text.get(block.span.start as usize..block.span.end as usize)?;
    if !body.is_ascii()
        || !super::table_rows::block_text_is_inert(body)
        || loop_block_has_disallowed_control_flow(body)
        || params
            .iter()
            .any(|param| local_identifier_declared_in_test_body(body, param))
    {
        return None;
    }
    let mut assertions = Vec::new();
    for row in &rows {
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
