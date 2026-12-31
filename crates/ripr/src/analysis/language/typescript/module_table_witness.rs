//! #23504: the row a call reads from a changed module lookup table.
//!
//! `const NAMES = { a: 'x', b: 'y' }` read once as `NAMES[n]` or `NAMES.b` in
//! a function's one returned expression is, for a call with literal arguments,
//! one literal: the row the key names. With that row in its place the
//! expression evaluates like the one that reads a scalar constant (#20531).
//! A row that is no literal, a spread, a computed key or a second read of the
//! table is not read.

use super::*;
use oxc_ast::ast::{
    BindingPattern, Declaration, LogicalOperator, ObjectPropertyKind, TSTypeQueryExprName,
    VariableDeclaration, VariableDeclarationKind,
};

/// The name the read row stands under in the returned expression.
pub(super) const ROW: &str = "__ripr_table_row";

/// The rows of one version of the table: key, and the literal as written.
type Rows = Vec<(String, String)>;

/// A table the edit changes in at least one row.
pub(super) struct TableEdit {
    old: Rows,
    new: Rows,
}

/// Where a returned expression reads the table.
pub(super) struct RowRead {
    /// The expression with [`ROW`] in place of the read.
    pub(super) expression: String,
    key: Key,
    /// The operator that hands over to a fallback the expression no longer has.
    fallback: Option<LogicalOperator>,
}

enum Key {
    Parameter(String),
    Literal(String),
}

impl TableEdit {
    /// `None` unless both versions of the module, which differ in the 1-based
    /// `line` alone, declare `name` once at the top level as a table of
    /// literal rows.
    pub(super) fn read(
        file: &Path,
        source: &str,
        name: &str,
        line: usize,
        (old_line, new_line): (&str, &str),
    ) -> Option<Self> {
        let mut lines: Vec<&str> = source.lines().collect();
        let changed = lines.get_mut(line.checked_sub(1)?)?;
        if *changed != new_line {
            return None;
        }
        *changed = old_line;
        let old = rows(file, &lines.join("\n"), name)?;
        let new = rows(file, source, name)?;
        (old != new).then_some(Self { old, new })
    }

    /// The old and the new literal of the row a call with these arguments
    /// reads. A key that one version lacks is not read.
    pub(super) fn row(
        &self,
        read: &RowRead,
        params: &[String],
        arguments: &[String],
    ) -> Option<[&str; 2]> {
        let key = match &read.key {
            Key::Literal(key) => key.clone(),
            Key::Parameter(name) => {
                let at = params.iter().position(|param| param == name)?;
                literal_key(arguments.get(at)?)?
            }
        };
        let find = |rows: &'_ Rows| rows.iter().position(|(name, _)| *name == key);
        let row = [
            self.old[find(&self.old)?].1.as_str(),
            self.new[find(&self.new)?].1.as_str(),
        ];
        row.iter()
            .all(|literal| keeps_fallback_out(read.fallback, literal))
            .then_some(row)
    }
}

/// Whether `<literal> ?? other` or `<literal> || other` is the literal.
fn keeps_fallback_out(operator: Option<LogicalOperator>, literal: &str) -> bool {
    match operator {
        None => true,
        Some(LogicalOperator::Coalesce) => literal != "null",
        Some(_) => {
            !matches!(literal, "null" | "false" | "''" | "\"\"")
                && numeric_literal_value(literal)
                    .is_none_or(|number| number.parse::<f64>().is_ok_and(|number| number != 0.0))
        }
    }
}

/// The property name a literal argument reads: a plain quoted string or a
/// whole number below 2^32 written without a sign, exponent or leading zero.
fn literal_key(argument: &str) -> Option<String> {
    let argument = argument.trim();
    if argument.chars().all(|digit| digit.is_ascii_digit()) {
        let number: u32 = argument.parse().ok()?;
        return (number.to_string() == argument).then(|| argument.to_string());
    }
    let quote = argument
        .chars()
        .next()
        .filter(|c| matches!(c, '\'' | '"'))?;
    let inner = argument.strip_prefix(quote)?.strip_suffix(quote)?;
    (!inner.contains(quote) && !inner.contains('\\')).then(|| inner.to_string())
}

fn uncast<'e, 'a>(mut expression: &'e Expression<'a>) -> &'e Expression<'a> {
    loop {
        expression = match expression {
            Expression::ParenthesizedExpression(inner) => &inner.expression,
            Expression::TSAsExpression(inner) => &inner.expression,
            Expression::TSSatisfiesExpression(inner) => &inner.expression,
            Expression::TSNonNullExpression(inner) => &inner.expression,
            other => return other,
        };
    }
}

fn rows(file: &Path, source: &str, name: &str) -> Option<Rows> {
    let name = name.to_string();
    parse_on_worker(file, source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let declarations = parsed.program.body.iter().filter_map(|statement| {
            let declaration: &VariableDeclaration<'_> = match statement {
                Statement::VariableDeclaration(declaration) => declaration,
                Statement::ExportNamedDeclaration(export) => match &export.declaration {
                    Some(Declaration::VariableDeclaration(declaration)) => declaration,
                    _ => return None,
                },
                _ => return None,
            };
            (declaration.kind == VariableDeclarationKind::Const).then_some(declaration)
        });
        let value = declarations
            .flat_map(|declaration| &declaration.declarations)
            .find_map(|declarator| match &declarator.id {
                BindingPattern::BindingIdentifier(id) if id.name == name.as_str() => {
                    declarator.init.as_ref()
                }
                _ => None,
            })?;
        let text = |span: oxc_span::Span| source.get(span.start as usize..span.end as usize);
        let literal = |value: &Expression<'_>| {
            text(uncast(value).span())
                .filter(|text| is_scalar_literal(text))
                .map(str::to_string)
        };
        let mut rows = Rows::new();
        match uncast(value) {
            Expression::ObjectExpression(object) => {
                for property in &object.properties {
                    let ObjectPropertyKind::ObjectProperty(property) = property else {
                        return None;
                    };
                    let key = property.key.static_name().filter(|_| !property.computed)?;
                    if key == "__proto__" || rows.iter().any(|(name, _)| *name == key) {
                        return None;
                    }
                    rows.push((key.to_string(), literal(&property.value)?));
                }
            }
            Expression::ArrayExpression(array) => {
                for (index, element) in array.elements.iter().enumerate() {
                    rows.push((index.to_string(), literal(element.as_expression()?)?));
                }
            }
            _ => return None,
        }
        Some(rows)
    })
    .ok()
    .flatten()
}

/// The one read of `table` in a returned expression, when it is the only
/// mention: `T[param]`, `T['key']`, `T[1]` or `T.key`, with a fallback after
/// `??` or `||` or without one.
pub(super) fn row_read(file: &Path, returned: &str, table: &str) -> Option<RowRead> {
    let source = format!("({returned})");
    let table = table.to_string();
    parse_on_worker(file, &source, move |file, source, allocator| {
        let parsed = Parser::new(allocator, source, source_type_for(file)).parse();
        if parsed.panicked || !parsed.errors.is_empty() {
            return None;
        }
        let mut reader = RowReader {
            table: &table,
            source,
            mentions: 0,
            type_mentions: 0,
            reads: Vec::new(),
            fallbacks: Vec::new(),
        };
        oxc_ast_visit::Visit::visit_program(&mut reader, &parsed.program);
        if reader.mentions != reader.type_mentions + 1 || source.contains(ROW) {
            return None;
        }
        let (read, key) = reader.reads.pop()?;
        let (span, fallback) = reader
            .fallbacks
            .iter()
            .find(|(left, ..)| *left == read)
            .map_or((read, None), |(_, whole, operator)| {
                (*whole, Some(*operator))
            });
        Some(RowRead {
            expression: format!(
                "{}{ROW}{}",
                source.get(1..span.start as usize)?,
                source.get(span.end as usize..source.len() - 1)?
            ),
            key,
            fallback,
        })
    })
    .ok()
    .flatten()
}

struct RowReader<'t> {
    table: &'t str,
    source: &'t str,
    mentions: usize,
    type_mentions: usize,
    reads: Vec<(oxc_span::Span, Key)>,
    /// The left side, the whole and the operator of each `a ?? b` and `a || b`.
    fallbacks: Vec<(oxc_span::Span, oxc_span::Span, LogicalOperator)>,
}

impl RowReader<'_> {
    fn is_table(&self, object: &Expression<'_>) -> bool {
        matches!(uncast(object), Expression::Identifier(id) if id.name == self.table)
    }
}

impl<'a> oxc_ast_visit::Visit<'a> for RowReader<'_> {
    fn enter_node(&mut self, kind: oxc_ast::ast_kind::AstKind<'a>) {
        use oxc_ast::ast_kind::AstKind;
        match kind {
            AstKind::IdentifierReference(id) if id.name == self.table => self.mentions += 1,
            // `NAMES[n as keyof typeof NAMES]`: the second one is a type.
            AstKind::TSTypeQuery(query)
                if matches!(&query.expr_name, TSTypeQueryExprName::IdentifierReference(id)
                    if id.name == self.table) =>
            {
                self.type_mentions += 1;
            }
            AstKind::LogicalExpression(logical) if logical.operator != LogicalOperator::And => {
                self.fallbacks
                    .push((uncast(&logical.left).span(), logical.span, logical.operator));
            }
            AstKind::StaticMemberExpression(member) if self.is_table(&member.object) => {
                self.reads
                    .push((member.span, Key::Literal(member.property.name.to_string())));
            }
            AstKind::ComputedMemberExpression(member) if self.is_table(&member.object) => {
                let key = match uncast(&member.expression) {
                    Expression::Identifier(id) => Some(Key::Parameter(id.name.to_string())),
                    other => {
                        let span = other.span();
                        self.source
                            .get(span.start as usize..span.end as usize)
                            .and_then(literal_key)
                            .map(Key::Literal)
                    }
                };
                if let Some(key) = key {
                    self.reads.push((member.span, key));
                }
            }
            _ => {}
        }
    }
}
