//! Literal tables a test file holds in a constant.
//!
//! `const rows = [[0, 0], [9, 3]]; it.each(rows)("%i", (n, want) => ..)` runs
//! the same cases as the table written in the call, so it is read the same way
//! (RIPR-SPEC-0243 rule 11, amended for #21502).
//!
//! Fail-closed. The table must be a `const` array literal whose name the whole
//! file mentions exactly twice, in its declaration and in the one place that
//! reads it, after the declaration. A `rows.push(..)`, an alias, an export
//! list, a second reader or a shadowing name is a third mention. `eval`, `with`
//! or a `\u` escape in the file refuses every table.

use super::object_rows::{ObjectRow, object_array_rows};
use super::table_rows::{literal_array_rows, literal_scalar_rows};
use super::*;
use oxc_ast_visit::{Visit, walk};

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct TableConstant {
    name: String,
    declared_end: u32,
    pub(crate) rows: TableConstantRows,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum TableConstantRows {
    /// `[[0, "a"], [9, "b"]]`
    Cells(Vec<Vec<String>>),
    /// `[0, 9]`, each value as a row of one cell.
    Values(Vec<Vec<String>>),
    /// `[{ n: 0, want: "a" }]`
    Objects(Vec<ObjectRow>),
}

/// The table `expression` names, when it is read after its declaration.
pub(crate) fn named_table<'t>(
    tables: &'t [TableConstant],
    expression: &Expression<'_>,
) -> Option<&'t TableConstant> {
    let Expression::Identifier(name) = super::tests_extract::runtime_expression(expression) else {
        return None;
    };
    tables
        .iter()
        .find(|table| table.name == name.name.as_str())
        .filter(|table| table.declared_end <= name.span.start)
}

/// Every table constant of the file.
pub(crate) fn table_constants(
    statements: &oxc_allocator::Vec<'_, Statement<'_>>,
    source: &str,
) -> Vec<TableConstant> {
    if ![".each(", ".for(", " of "]
        .iter()
        .any(|use_| source.contains(use_))
    {
        return Vec::new();
    }
    let text = SourceText::new(source);
    let mut reader = Tables {
        source: &text,
        tables: Vec::new(),
        mentions: std::collections::HashMap::new(),
    };
    for statement in statements {
        // Another module could change an exported table.
        if !matches!(statement, Statement::ExportNamedDeclaration(_)) {
            reader.visit_statement(statement);
        } else {
            let before = reader.tables.len();
            reader.visit_statement(statement);
            reader.tables.truncate(before);
        }
    }
    let Tables {
        mut tables,
        mentions,
        ..
    } = reader;
    tables.retain(|table| mentions.get(&table.name) == Some(&2));
    if tables.is_empty()
        || source.contains("\\u")
        || super::table_rows::statements_hold_dynamic_code(statements)
    {
        return Vec::new();
    }
    tables
}

struct Tables<'s, 't> {
    source: &'s SourceText<'t>,
    tables: Vec<TableConstant>,
    mentions: std::collections::HashMap<String, usize>,
}

impl<'a> Visit<'a> for Tables<'_, '_> {
    fn visit_identifier_reference(&mut self, it: &oxc_ast::ast::IdentifierReference<'a>) {
        *self.mentions.entry(it.name.to_string()).or_default() += 1;
    }

    fn visit_binding_identifier(&mut self, it: &oxc_ast::ast::BindingIdentifier<'a>) {
        *self.mentions.entry(it.name.to_string()).or_default() += 1;
    }

    fn visit_variable_declaration(&mut self, it: &oxc_ast::ast::VariableDeclaration<'a>) {
        walk::walk_variable_declaration(self, it);
        if it.kind != oxc_ast::ast::VariableDeclarationKind::Const || it.declare {
            return;
        }
        for declarator in &it.declarations {
            let oxc_ast::ast::BindingPattern::BindingIdentifier(name) = &declarator.id else {
                continue;
            };
            let Some(Expression::ArrayExpression(table)) = declarator
                .init
                .as_ref()
                .map(super::tests_extract::runtime_expression)
            else {
                continue;
            };
            let rows = literal_array_rows(table, self.source)
                .map(TableConstantRows::Cells)
                .or_else(|| literal_scalar_rows(table, self.source).map(TableConstantRows::Values))
                .or_else(|| object_array_rows(table, self.source).map(TableConstantRows::Objects));
            if let Some(rows) = rows {
                self.tables.push(TableConstant {
                    name: name.name.to_string(),
                    declared_end: it.span.end,
                    rows,
                });
            }
        }
    }
}
