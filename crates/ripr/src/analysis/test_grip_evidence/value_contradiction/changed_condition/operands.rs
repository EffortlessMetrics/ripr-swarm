//! The operands of a changed condition that are not integers themselves but
//! are read as one: a field of a record, the variant of a plain enum, a `bool`,
//! the length of a string or a list, how a string compares, whether an `Option`
//! holds a value, and an `f64`.
//!
//! `kind == Kind::Paid && total > 50` turns at one variant and one integer.
//! With `kind` given the number of its variant, the condition is one over
//! integers, and so is every call whose argument spells a variant.

use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode, TextRange, ast,
    ast::{BinaryOp, CmpOp, HasArgList, HasGenericArgs, HasName},
};

/// The integer that a condition reads from the argument of one parameter.
pub(super) enum Operand {
    /// The argument itself.
    AsWritten,
    /// This field of the record that the argument spells.
    Field { record: String, field: String },
    /// One for `true` and zero for `false`.
    Truth,
    /// The position of the argument's variant among these, the ones that
    /// either version names.
    Variant(Vec<String>),
    /// How many bytes or elements the argument holds.
    Length,
    /// One when the string that the argument spells passes this test.
    Text(TextTest),
    /// One for `Some(..)` and zero for `None`.
    Presence,
    /// The argument's millionths. An `f64` that is only compared, with literals
    /// and with others read this way, answers as they do.
    Millionths,
}

/// A question about a string that a literal answers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum TextTest {
    Is(String),
    StartsWith(String),
    EndsWith(String),
    Contains(String),
}

impl TextTest {
    fn of_method(method: &str, literal: String) -> Option<Self> {
        match method {
            "starts_with" => Some(Self::StartsWith(literal)),
            "ends_with" => Some(Self::EndsWith(literal)),
            "contains" => Some(Self::Contains(literal)),
            _ => None,
        }
    }

    fn passes(&self, text: &str) -> bool {
        match self {
            Self::Is(other) => text == other,
            Self::StartsWith(part) => text.starts_with(part),
            Self::EndsWith(part) => text.ends_with(part),
            Self::Contains(part) => text.contains(part),
        }
    }
}

/// Any variant that neither version names compares unequal to all that they do.
const UNNAMED_VARIANT: usize = 1_000;

/// Starts the name of each integer that stands for a record's field.
pub(super) const FIELD_PREFIX: &str = "ripr_operand_";

/// Both versions of a condition, new and old, rewritten to read integers in
/// place of one parameter.
pub(super) struct ReadOperands {
    pub(super) conditions: (String, String),
    /// The name and type of each integer, and what the argument gives for it.
    pub(super) operands: Vec<(String, &'static str, Operand)>,
}

/// `None` when either version reads `name`, a parameter of type `ty`, in a way
/// that no integer stands for.
pub(super) fn read_operands(
    name: &str,
    ty: &str,
    (new, old): (&str, &str),
) -> Option<ReadOperands> {
    let plain = ty.trim_start_matches('&').trim();
    if plain.starts_with("mut ") || plain.starts_with('\'') {
        return None;
    }
    let read = |ty: &'static str, operand: Operand| {
        Some(ReadOperands {
            conditions: (rewrite(new, name, &operand)?, rewrite(old, name, &operand)?),
            operands: vec![(name.to_string(), ty, operand)],
        })
    };
    if plain == "bool" {
        return read("u8", Operand::Truth);
    }
    if plain == "f64" {
        return read("i64", Operand::Millionths);
    }
    if plain == "str" || plain == "String" {
        return read_text(name, (new, old));
    }
    if plain.starts_with('[') || plain.starts_with("Vec<") {
        return read("usize", Operand::Length);
    }
    if plain.starts_with("Option<") {
        return read("u8", Operand::Presence);
    }
    if !plain
        .bytes()
        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
    {
        return None;
    }
    let mut variants = Vec::new();
    for condition in [new, old] {
        variants.extend(compared_variants(condition, name)?);
    }
    if variants.is_empty() {
        return read_fields(name, plain, (new, old));
    }
    variants.sort_unstable();
    variants.dedup();
    read("u32", Operand::Variant(variants))
}

/// [`read_operands`] for a parameter that is read only through its fields.
fn read_fields(name: &str, record: &str, (new, old): (&str, &str)) -> Option<ReadOperands> {
    let mut fields = Vec::new();
    let mut conditions = Vec::new();
    for condition in [new, old] {
        let tail = expression(condition)?;
        let mut edits = Vec::new();
        for read in reads_of(&tail, name) {
            let access = read.syntax().parent().and_then(ast::FieldExpr::cast)?;
            let field = access.name_ref()?.text().to_string();
            let integer = format!("{FIELD_PREFIX}{name}_{field}");
            let text = if is_truth_value(&access) {
                format!("({integer} == 1)")
            } else {
                integer.clone()
            };
            edits.push((access.syntax().text_range(), text));
            if !fields.iter().any(|(known, _)| *known == integer) {
                fields.push((integer, field));
            }
        }
        conditions.push(with_edits(&tail, edits)?);
    }
    let old = conditions.pop()?;
    let new = conditions.pop()?;
    let operands = fields
        .into_iter()
        .map(|(integer, field)| {
            let operand = Operand::Field {
                record: record.to_string(),
                field,
            };
            // The field's own type is not seen. Without arithmetic, a
            // comparison answers the same in any type that holds its sides.
            (integer, "i64", operand)
        })
        .collect();
    Some(ReadOperands {
        conditions: (new, old),
        operands,
    })
}

/// [`read_operands`] for a string: each question about it is an integer.
fn read_text(name: &str, (new, old): (&str, &str)) -> Option<ReadOperands> {
    let mut tests: Vec<TextTest> = Vec::new();
    let mut reads_length = false;
    let length = format!("{FIELD_PREFIX}{name}_len");
    let mut conditions = Vec::new();
    for condition in [new, old] {
        let tail = expression(condition)?;
        let mut edits = Vec::new();
        for read in reads_of(&tail, name) {
            let call = read.syntax().parent().and_then(ast::MethodCallExpr::cast);
            let (range, test, unequal) = if let Some(call) = call {
                let range = call.syntax().text_range();
                let method = call.name_ref()?.text().to_string();
                let mut arguments = call.arg_list()?.args();
                match (method.as_str(), arguments.next(), arguments.next()) {
                    ("len", None, None) => {
                        reads_length = true;
                        edits.push((range, length.clone()));
                        continue;
                    }
                    ("is_empty", None, None) => {
                        reads_length = true;
                        edits.push((range, format!("({length} == 0)")));
                        continue;
                    }
                    (_, Some(literal), None) => (
                        range,
                        TextTest::of_method(&method, text_literal(&literal)?)?,
                        false,
                    ),
                    _ => return None,
                }
            } else {
                let (own, other) = comparison_sides(&read)?;
                let comparison = own.parent().and_then(ast::BinExpr::cast)?;
                let BinaryOp::CmpOp(CmpOp::Eq { negated }) = comparison.op_kind()? else {
                    return None;
                };
                let range = comparison.syntax().text_range();
                (range, TextTest::Is(text_literal(&other)?), negated)
            };
            let at = tests.iter().position(|known| *known == test);
            let at = at.unwrap_or_else(|| {
                tests.push(test);
                tests.len() - 1
            });
            let answer = usize::from(!unequal);
            edits.push((range, format!("({FIELD_PREFIX}{name}_{at} == {answer})")));
        }
        conditions.push(with_edits(&tail, edits)?);
    }
    let old = conditions.pop()?;
    let new = conditions.pop()?;
    let mut operands = tests
        .into_iter()
        .enumerate()
        .map(|(at, test)| {
            (
                format!("{FIELD_PREFIX}{name}_{at}"),
                "u8",
                Operand::Text(test),
            )
        })
        .collect::<Vec<_>>();
    if reads_length {
        operands.push((length, "usize", Operand::Length));
    }
    Some(ReadOperands {
        conditions: (new, old),
        operands,
    })
}

/// The text of a string literal, or of a `char` literal as a string.
fn text_literal(value: &ast::Expr) -> Option<String> {
    let ast::Expr::Literal(literal) = value else {
        return None;
    };
    match literal.kind() {
        ast::LiteralKind::String(text) => Some(text.value().ok()?.to_string()),
        ast::LiteralKind::Char(text) => Some(text.value().ok()?.to_string()),
        _ => None,
    }
}

/// The text that `value` spells: a literal, or an owned copy of one.
fn spelled_text(value: &ast::Expr) -> Option<String> {
    match value {
        ast::Expr::Literal(literal) => {
            let ast::LiteralKind::String(text) = literal.kind() else {
                return None;
            };
            Some(text.value().ok()?.to_string())
        }
        ast::Expr::MethodCallExpr(call) => {
            let method = call.name_ref()?.text().to_string();
            let owned = matches!(method.as_str(), "to_string" | "to_owned" | "into");
            (owned && call.arg_list()?.args().next().is_none())
                .then(|| spelled_text(&call.receiver()?))
                .flatten()
        }
        ast::Expr::CallExpr(call) => {
            let callee = call.expr()?.syntax().text().to_string();
            let mut arguments = call.arg_list()?.args();
            match (callee.as_str(), arguments.next(), arguments.next()) {
                ("String::from", Some(argument), None) => spelled_text(&argument),
                ("String::new", None, None) => Some(String::new()),
                _ => None,
            }
        }
        _ => None,
    }
}

/// Whether `access` stands where only a `bool` can: as the whole condition, a
/// side of `&&` or `||`, or under `!`.
fn is_truth_value(access: &ast::FieldExpr) -> bool {
    let mut parent = access.syntax().parent();
    while let Some(node) = parent
        .clone()
        .filter(|node| ast::ParenExpr::can_cast(node.kind()))
    {
        parent = node.parent();
    }
    let Some(parent) = parent else {
        return false;
    };
    if let Some(prefix) = ast::PrefixExpr::cast(parent.clone()) {
        return prefix.op_kind() == Some(ast::UnaryOp::Not);
    }
    match ast::BinExpr::cast(parent) {
        Some(binary) => matches!(binary.op_kind(), Some(BinaryOp::LogicOp(_))),
        None => true,
    }
}

impl Operand {
    /// The integer that `argument` gives, as a literal.
    pub(super) fn of(&self, argument: &str) -> Option<String> {
        let borrowed = || match expression(argument)? {
            ast::Expr::RefExpr(borrow) if borrow.mut_token().is_none() => borrow.expr(),
            value => Some(value),
        };
        let number = match self {
            Self::AsWritten => return Some(argument.to_string()),
            Self::Field { record, field } => {
                let ast::Expr::RecordExpr(literal) = borrowed()? else {
                    return None;
                };
                if literal.path()?.segment()?.syntax().text() != record.as_str() {
                    return None;
                }
                let value = literal
                    .record_expr_field_list()?
                    .fields()
                    .find(|spelled| spelled.name_ref().is_some_and(|name| name.text() == field))?
                    .expr()?
                    .syntax()
                    .text()
                    .to_string();
                return Some(truth(&value).unwrap_or(value));
            }
            Self::Truth => return truth(argument),
            Self::Variant(variants) => {
                let variant = variant_of(&borrowed()?)?;
                variants
                    .iter()
                    .position(|named| *named == variant)
                    .unwrap_or(UNNAMED_VARIANT)
            }
            Self::Millionths => return Some(millionths(&borrowed()?)?.to_string()),
            Self::Length => length(&borrowed()?)?,
            Self::Text(test) => usize::from(test.passes(&spelled_text(&borrowed()?)?)),
            Self::Presence => match borrowed()? {
                ast::Expr::PathExpr(path) if path.syntax().text() == "None" => 0,
                ast::Expr::CallExpr(call)
                    if call.expr()?.syntax().text() == "Some"
                        && call.arg_list()?.args().count() == 1 =>
                {
                    1
                }
                _ => return None,
            },
        };
        Some(number.to_string())
    }
}

fn truth(value: &str) -> Option<String> {
    match value.trim() {
        "true" => Some("1".to_string()),
        "false" => Some("0".to_string()),
        _ => None,
    }
}

/// `condition` with every read of `name` replaced by its integer. `None` when
/// one of them is another kind of read.
fn rewrite(condition: &str, name: &str, operand: &Operand) -> Option<String> {
    let tail = expression(condition)?;
    let mut edits: Vec<(TextRange, String)> = Vec::new();
    for read in reads_of(&tail, name) {
        let parent = read.syntax().parent()?;
        match operand {
            Operand::AsWritten | Operand::Field { .. } | Operand::Text(_) => return None,
            Operand::Truth => {
                edits.push((read.syntax().text_range(), format!("({name} == 1)")));
            }
            Operand::Variant(variants) => {
                let (comparison, compared, variant) = variant_comparison(&read)?;
                let position = variants.iter().position(|named| *named == variant)?;
                edits.push((compared.syntax().text_range(), position.to_string()));
                let own = comparison
                    .lhs()
                    .into_iter()
                    .chain(comparison.rhs())
                    .find(|side| side.syntax().text_range() != compared.syntax().text_range())?;
                edits.push((own.syntax().text_range(), name.to_string()));
            }
            Operand::Millionths => {
                let (own, other) = comparison_sides(&read)?;
                // `*x` compares as `x` does.
                edits.push((own.text_range(), name.to_string()));
                match &other {
                    ast::Expr::PathExpr(_) => {}
                    literal => edits.push((
                        literal.syntax().text_range(),
                        millionths(literal)?.to_string(),
                    )),
                }
            }
            Operand::Length | Operand::Presence => {
                let call = ast::MethodCallExpr::cast(parent)?;
                if call.arg_list()?.args().next().is_some() {
                    return None;
                }
                let method = call.name_ref()?.syntax().text().to_string();
                let integer = match (operand, method.as_str()) {
                    (Operand::Length, "len") => name.to_string(),
                    (Operand::Length, "is_empty") | (Operand::Presence, "is_none") => {
                        format!("({name} == 0)")
                    }
                    (Operand::Presence, "is_some") => format!("({name} == 1)"),
                    _ => return None,
                };
                edits.push((call.syntax().text_range(), integer));
            }
        }
    }
    with_edits(&tail, edits)
}

/// The text of `tail` with each range replaced.
fn with_edits(tail: &ast::Expr, mut edits: Vec<(TextRange, String)>) -> Option<String> {
    let start = tail.syntax().text_range().start();
    edits.sort_by_key(|(range, _)| range.start());
    let text = tail.syntax().text().to_string();
    let mut rewritten = String::with_capacity(text.len());
    let mut copied = 0;
    for (range, integer) in edits {
        rewritten.push_str(text.get(copied..usize::from(range.start() - start))?);
        rewritten.push_str(&integer);
        copied = usize::from(range.end() - start);
    }
    rewritten.push_str(text.get(copied..)?);
    Some(rewritten)
}

/// The variants that `condition` compares `name` with. `None` when it compares
/// `name` with a variant in one place and reads it otherwise in another.
fn compared_variants(condition: &str, name: &str) -> Option<Vec<String>> {
    let reads = reads_of(&expression(condition)?, name);
    let count = reads.len();
    let variants = reads
        .iter()
        .filter_map(variant_comparison)
        .map(|(_, _, variant)| variant)
        .collect::<Vec<_>>();
    (variants.is_empty() || variants.len() == count).then_some(variants)
}

/// The side of a comparison that is `read` or `*read`, and the other side.
fn comparison_sides(read: &ast::PathExpr) -> Option<(SyntaxNode, ast::Expr)> {
    let mut own = read.syntax().clone();
    if let Some(deref) = own.parent().and_then(ast::PrefixExpr::cast)
        && deref.op_kind() == Some(ast::UnaryOp::Deref)
    {
        own = deref.syntax().clone();
    }
    let comparison = own.parent().and_then(ast::BinExpr::cast)?;
    if !matches!(comparison.op_kind()?, BinaryOp::CmpOp(_)) {
        return None;
    }
    let (left, right) = (comparison.lhs()?, comparison.rhs()?);
    let other = if *left.syntax() == own { right } else { left };
    Some((own, other))
}

/// The millionths of a decimal literal such as `-12.5`. `None` for an exponent,
/// for a digit below a millionth, and for ten digits or more before the point,
/// so that two literals that differ here are two values of an `f64`.
fn millionths(value: &ast::Expr) -> Option<i64> {
    if let ast::Expr::PrefixExpr(negated) = value {
        let positive = negated.expr()?;
        return (negated.op_kind()? == ast::UnaryOp::Neg
            && matches!(positive, ast::Expr::Literal(_)))
        .then(|| millionths(&positive))?
        .map(|number| -number);
    }
    let ast::Expr::Literal(literal) = value else {
        return None;
    };
    let text = literal.syntax().text().to_string().replace('_', "");
    let text = text.strip_suffix("f64").unwrap_or(&text);
    let (whole, part) = text.split_once('.').unwrap_or((text, ""));
    let digits = |text: &str| text.bytes().all(|byte| byte.is_ascii_digit());
    if whole.is_empty() || whole.len() > 9 || part.len() > 6 || !digits(whole) || !digits(part) {
        return None;
    }
    format!("{whole}{part:0<6}").parse().ok()
}

/// The `==` or `!=` that `read` is a side of, its other side, and the variant
/// which that side names. `*read` is a side too.
fn variant_comparison(read: &ast::PathExpr) -> Option<(ast::BinExpr, ast::Expr, String)> {
    let (own, other) = comparison_sides(read)?;
    let comparison = own.parent().and_then(ast::BinExpr::cast)?;
    if !matches!(comparison.op_kind()?, BinaryOp::CmpOp(CmpOp::Eq { .. })) {
        return None;
    }
    let variant = variant_of(&other)?;
    Some((comparison, other, variant))
}

/// `Paid` for the path `Kind::Paid`. An associated constant (`Kind::DEFAULT`)
/// names no variant, and a bare name may be a local or a constant.
fn variant_of(expression: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expression else {
        return None;
    };
    let path = path.path()?;
    path.qualifier()?;
    let segment = path.segment()?;
    if segment.generic_arg_list().is_some() {
        return None;
    }
    let name = segment.name_ref()?.text().to_string();
    let starts_a_type = name.starts_with(|first: char| first.is_ascii_uppercase());
    let spells_a_constant = name.len() > 1 && !name.contains(|ch: char| ch.is_ascii_lowercase());
    (starts_a_type && !spells_a_constant).then_some(name)
}

/// How many bytes a string literal holds, or how many elements a list spells.
fn length(value: &ast::Expr) -> Option<usize> {
    match value {
        ast::Expr::Literal(_) => Some(spelled_text(value)?.len()),
        ast::Expr::ArrayExpr(array) => match array.kind() {
            ast::ArrayExprKind::ElementList(elements) => Some(elements.count()),
            ast::ArrayExprKind::Repeat { .. } => None,
        },
        ast::Expr::MethodCallExpr(call) => {
            let method = call.name_ref()?.syntax().text().to_string();
            let owned = matches!(
                method.as_str(),
                "to_string" | "to_owned" | "to_vec" | "into"
            );
            (owned && call.arg_list()?.args().next().is_none())
                .then(|| length(&call.receiver()?))
                .flatten()
        }
        ast::Expr::CallExpr(call) => {
            let callee = call.expr()?.syntax().text().to_string();
            let mut arguments = call.arg_list()?.args();
            let argument = arguments.next();
            match (callee.as_str(), argument, arguments.next()) {
                ("String::from" | "Vec::from", Some(argument), None) => length(&argument),
                ("String::new" | "Vec::new", None, None) => Some(0),
                _ => None,
            }
        }
        ast::Expr::MacroExpr(call) => {
            let call = call.macro_call()?;
            if call.path()?.syntax().text() != "vec" {
                return None;
            }
            let tokens = call.token_tree()?.syntax().text().to_string();
            let elements = tokens.trim().get(1..tokens.trim().len().checked_sub(1)?)?;
            length(&expression(&format!("[{elements}]"))?)
        }
        _ => None,
    }
}

fn reads_of(expression: &ast::Expr, name: &str) -> Vec<ast::PathExpr> {
    expression
        .syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter(|path| path.syntax().text() == name)
        .collect()
}

/// `text` as one expression.
fn expression(text: &str) -> Option<ast::Expr> {
    let parse = parse_clean_source_file_memoized(&format!("fn f() {{ let v = {text}\n; }}"))?;
    let tree = parse.tree();
    let mut statements = tree.syntax().descendants().filter_map(ast::LetStmt::cast);
    let binding = statements.next()?;
    binding.pat().and_then(|pattern| match pattern {
        ast::Pat::IdentPat(pattern) => pattern.name(),
        _ => None,
    })?;
    binding.initializer()
}

#[cfg(test)]
mod tests;
