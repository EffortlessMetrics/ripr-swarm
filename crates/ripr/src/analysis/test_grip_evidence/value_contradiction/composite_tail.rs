//! An owner whose tail is a struct, array or tuple literal, read one leaf at
//! a time (#20262).
//!
//! `Row { total: a + b }` against `Row { total: a - b }` holds the same value
//! at `f(11, 0)`, and `[Row { total: 0 }, Row { total: a + b }]` holds the
//! same element 0 at every input. Each leaf expression of the literal becomes
//! its own function, read by the ordinary [`OwnerFold`], and an assertion is
//! compared only on the leaves its field and index projection selects.
//!
//! Like the other readings here this only withholds credit: a leaf the fold
//! does not complete, any difference between the versions outside the leaf
//! expressions, a tail of more than [`MAX_LEAVES`] leaves, or a projection the
//! literal does not spell keeps the assertion's reading.

use super::owner_fold::{Folded, OwnerFold, apply_edits};
use super::{FoldHelpers, bool_payload_operand_range, shared_constructor_payloads, strip_parens};
use crate::analysis::syntax::parse_clean_source_file_memoized;
use ra_ap_syntax::{
    AstNode, SyntaxNode,
    ast::{self, HasName},
};
use std::collections::BTreeMap;

/// The most leaves a tail may hold. Each leaf is its own function holding the
/// whole owner, parsed once per version and probe, so the cost grows with the
/// square of the leaf count; a wider literal keeps the previous reading.
const MAX_LEAVES: usize = 32;

/// One step from a value to a part of it: `.total`, `.0` or `[1]`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Step {
    Field(String),
    Index(usize),
}

/// One leaf expression of the tail literal, on both versions.
struct Leaf {
    path: Vec<Step>,
    current: OwnerFold,
    baseline: OwnerFold,
    /// Whether the two versions spell this leaf differently.
    changed: bool,
}

/// The leaves of a literal tail shared by both owner versions.
pub(super) struct CompositeTail {
    leaves: Vec<Leaf>,
}

impl CompositeTail {
    /// [`Self::read`] for the texts the equality reading folds: the payloads
    /// of one constructor both versions share (`Some([0, a + b])`), else the
    /// versions as written, with the helpers both of them call.
    pub(super) fn of_versions(
        current: &str,
        baseline: &str,
        helpers: Option<&FoldHelpers>,
    ) -> Option<Self> {
        let peeled = shared_constructor_payloads(current, baseline);
        let (current, baseline) = match &peeled {
            Some((current, baseline)) => (current.as_str(), baseline.as_str()),
            None => (current, baseline),
        };
        let helpers = helpers
            .map(|helpers| helpers.called_only_in(&[current, baseline]))
            .unwrap_or_default();
        Self::read(current, baseline, &helpers)
    }

    /// `None` unless both versions' tails are one literal with other leaf
    /// expressions: the same struct and variant paths, wrappers, field names
    /// and order and element count, the same items in the body, and at most
    /// [`MAX_LEAVES`] leaves. It holds at least one struct or array, over
    /// parameters of one declared integer width: that width bounds the leaf
    /// arithmetic, whose own type (a field's) the function text does not name.
    fn read(current: &str, baseline: &str, helpers: &FoldHelpers) -> Option<Self> {
        let current = literal_tail(current)?;
        let baseline = literal_tail(baseline)?;
        // A variant or struct name that changed beside a leaf makes the two
        // values differ whatever the leaves hold.
        if current.frame != baseline.frame || current.leaves.len() != baseline.leaves.len() {
            return None;
        }
        let leaves = current
            .leaves
            .into_iter()
            .zip(baseline.leaves)
            .map(|(current_leaf, baseline_leaf)| {
                if current_leaf.path != baseline_leaf.path {
                    return None;
                }
                let read = |text: &str, range| {
                    Some(
                        OwnerFold::read(text)?
                            .with_operand_range(Some(range))
                            .with_helpers(helpers.clone()),
                    )
                };
                Some(Leaf {
                    changed: current_leaf.expression != baseline_leaf.expression,
                    current: read(&current_leaf.function, current.width)?,
                    baseline: read(&baseline_leaf.function, baseline.width)?,
                    path: current_leaf.path,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self { leaves })
    }

    /// Whether some leaf's two versions differ somewhere, by `differ`.
    pub(super) fn versions_differ(&self, differ: impl Fn(&OwnerFold, &OwnerFold) -> bool) -> bool {
        let spelled_changed = self.leaves.iter().any(|leaf| leaf.changed);
        self.leaves
            .iter()
            .filter(|leaf| leaf.changed || !spelled_changed)
            .any(|leaf| differ(&leaf.current, &leaf.baseline))
    }

    /// Whether the part `projection` selects holds one value on both versions
    /// at `arguments`: `Some(false)` when every selected leaf agrees and no
    /// leaf differs at all, `Some(true)` when they agree while a leaf outside
    /// the selection differs, `None` otherwise. Every leaf the change can
    /// reach must also complete on both versions, so that one version
    /// panicking outside the selection is not read as agreement: the leaves
    /// spelled differently, or all of them when the change sits ahead of the
    /// literal.
    pub(super) fn agrees_at(
        &self,
        projection: &[Step],
        receiver: Option<&BTreeMap<String, i128>>,
        arguments: &[String],
    ) -> Option<bool> {
        let spelled_changed = self.leaves.iter().any(|leaf| leaf.changed);
        let mut selected = false;
        let mut differs_elsewhere = false;
        for leaf in &self.leaves {
            let under = leaf.path.starts_with(projection);
            selected |= under;
            if !under && spelled_changed && !leaf.changed {
                continue;
            }
            let value = |fold: &OwnerFold| {
                let values = fold.call_values(arguments)?;
                match fold.at(receiver, &values)? {
                    Folded::Scalar(value) => Some(value),
                    Folded::Tuple(_) => None,
                }
            };
            let differs = value(&leaf.current)? != value(&leaf.baseline)?;
            if under && differs {
                return None;
            }
            differs_elsewhere |= differs;
        }
        selected.then_some(differs_elsewhere)
    }
}

/// One version's tail literal.
struct LiteralTail {
    /// Every token of the tail outside the leaf expressions, and every item
    /// the body declares (a `use` can rebind a path the literal names).
    frame: Vec<String>,
    /// The parameters' one shared integer width.
    width: (i128, i128),
    leaves: Vec<LeafFunction>,
}

struct LeafFunction {
    path: Vec<Step>,
    expression: String,
    /// The owner with its tail replaced by this leaf. The return type reads
    /// `bool`, which names no width, so the parameters' width guards it.
    function: String,
}

fn literal_tail(text: &str) -> Option<LiteralTail> {
    let parse = parse_clean_source_file_memoized(text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let body = function.body()?;
    let tail = body.tail_expr()?;
    let return_type = function.ret_type()?.ty()?.syntax().text_range();
    let mut leaves = Vec::new();
    let mut aggregate = false;
    collect_leaves(tail.clone(), &mut Vec::new(), &mut leaves, &mut aggregate)?;
    // An attribute (`#[cfg]` on a field) can drop part of the literal.
    if !aggregate
        || leaves.len() > MAX_LEAVES
        || tail
            .syntax()
            .descendants()
            .any(|node| ast::Attr::can_cast(node.kind()))
    {
        return None;
    }
    let parameters: Vec<String> = function
        .param_list()?
        .params()
        .filter_map(|param| match param.pat()? {
            ast::Pat::IdentPat(name) => Some(name.name()?.text().to_string()),
            _ => None,
        })
        .collect();
    if leaves
        .iter()
        .any(|(_, leaf)| !leaf_arithmetic_has_the_parameter_type(leaf, &parameters))
    {
        return None;
    }
    let mut frame = Vec::new();
    let tokens = |node: &SyntaxNode| {
        node.descendants_with_tokens()
            .filter_map(|element| element.into_token())
            .filter(|token| !token.kind().is_trivia())
    };
    for token in tokens(tail.syntax()) {
        let range = token.text_range();
        match leaves
            .iter()
            .find(|(_, leaf)| leaf.syntax().text_range().contains_range(range))
        {
            // One placeholder per leaf, at its first token.
            Some((_, leaf)) if leaf.syntax().text_range().start() == range.start() => {
                frame.push(String::new());
            }
            Some(_) => {}
            None => frame.push(token.text().to_string()),
        }
    }
    for item in body.syntax().descendants().filter_map(ast::Item::cast) {
        frame.extend(tokens(item.syntax()).map(|token| token.text().to_string()));
    }
    let leaves = leaves
        .into_iter()
        .map(|(path, leaf)| {
            let expression = leaf.syntax().text().to_string();
            let function = apply_edits(
                text,
                vec![
                    (return_type, "bool".to_string()),
                    (tail.syntax().text_range(), expression.clone()),
                ],
            )?;
            Some(LeafFunction {
                path,
                expression,
                function,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    let width = bool_payload_operand_range(&leaves.first()?.function)?;
    Some(LiteralTail {
        frame,
        width,
        leaves,
    })
}

/// Whether the parameters' width is the width of `leaf`'s arithmetic. The
/// leaf's own type (a `u8` field, an element of `[u8; 2]`) is not in the
/// function text, and Rust infers a literal's type from it:
/// `((if a == 0 { 255 } else { 1 }) + 1) * 0` overflows as a `u8` whatever
/// width `a` has. A leaf with no arithmetic is read as before. One with
/// arithmetic must be built only of parameters, integer literals, parentheses,
/// negation, `+ - * / %` and comparisons, and name a parameter: every operand
/// of such a tree has one type, the parameter's. A cast, shift, call, block,
/// `if` or logical operator may hold arithmetic of another type.
fn leaf_arithmetic_has_the_parameter_type(leaf: &ast::Expr, parameters: &[String]) -> bool {
    use ast::{ArithOp, BinaryOp};
    let arithmetic = |node: &SyntaxNode| {
        ast::BinExpr::cast(node.clone())
            .and_then(|binary| binary.op_kind())
            .is_some_and(|op| matches!(op, BinaryOp::ArithOp(_) | BinaryOp::Assignment { .. }))
            || ast::PrefixExpr::cast(node.clone())
                .is_some_and(|prefix| prefix.op_kind() == Some(ast::UnaryOp::Neg))
    };
    if !leaf.syntax().descendants().any(|node| arithmetic(&node)) {
        return true;
    }
    let mut names_parameter = false;
    for node in leaf.syntax().descendants() {
        let Some(expression) = ast::Expr::cast(node) else {
            continue;
        };
        let plain = match expression {
            ast::Expr::Literal(literal) => matches!(literal.kind(), ast::LiteralKind::IntNumber(_)),
            ast::Expr::ParenExpr(_) => true,
            ast::Expr::PrefixExpr(prefix) => prefix.op_kind() == Some(ast::UnaryOp::Neg),
            ast::Expr::BinExpr(binary) => matches!(
                binary.op_kind(),
                Some(
                    BinaryOp::ArithOp(
                        ArithOp::Add | ArithOp::Sub | ArithOp::Mul | ArithOp::Div | ArithOp::Rem
                    ) | BinaryOp::CmpOp(_)
                )
            ),
            ast::Expr::PathExpr(path) => {
                let name = path.syntax().text().to_string();
                let parameter = parameters.contains(&name);
                names_parameter |= parameter;
                parameter
            }
            _ => false,
        };
        if !plain {
            return false;
        }
    }
    names_parameter
}

/// The leaf expressions of `expression` with their paths; `aggregate` is set
/// once a struct or array literal is met. A functional update (`..rest`)
/// or a repeat array (`[x; n]`) is not read.
fn collect_leaves(
    expression: ast::Expr,
    path: &mut Vec<Step>,
    leaves: &mut Vec<(Vec<Step>, ast::Expr)>,
    aggregate: &mut bool,
) -> Option<()> {
    let parts: Vec<(Step, ast::Expr)> = match expression {
        ast::Expr::RecordExpr(record) => {
            *aggregate = true;
            let list = record.record_expr_field_list()?;
            if list.spread().is_some() || list.dotdot_token().is_some() {
                return None;
            }
            list.fields()
                .map(|field| {
                    let name = field.field_name()?.text().to_string();
                    Some((Step::Field(name), field.expr()?))
                })
                .collect::<Option<_>>()?
        }
        ast::Expr::ArrayExpr(array) => {
            *aggregate = true;
            if array.semicolon_token().is_some() {
                return None;
            }
            array
                .exprs()
                .enumerate()
                .map(|(index, element)| (Step::Index(index), element))
                .collect()
        }
        ast::Expr::TupleExpr(tuple) => tuple
            .fields()
            .enumerate()
            .map(|(index, element)| (Step::Field(index.to_string()), element))
            .collect(),
        leaf => {
            leaves.push((path.clone(), leaf));
            return Some(());
        }
    };
    for (step, part) in parts {
        path.push(step);
        collect_leaves(part, path, leaves, aggregate)?;
        path.pop();
    }
    Some(())
}

/// `operand` split into what it reads a part of and the path to that part:
/// `f(1, 2)[1].total` is `f(1, 2)` and `[1]`, `.total`; `&v.total` is `v` and
/// `.total`. An operand with no projection is itself. `None` for an index
/// that is not an integer literal.
pub(super) fn split_projection(operand: &str) -> Option<(String, Vec<Step>)> {
    let unprojected = || Some((operand.to_string(), Vec::new()));
    let wrapped = format!("const RIPR: () = {};", operand.trim());
    let Some(mut expression) = parse_clean_source_file_memoized(&wrapped).and_then(|parse| {
        parse
            .tree()
            .syntax()
            .children()
            .find_map(ast::Const::cast)
            .filter(|item| item.name().is_some())?
            .body()
    }) else {
        return unprojected();
    };
    let mut path = Vec::new();
    loop {
        expression = strip_parens(expression)?;
        expression = match expression {
            ast::Expr::RefExpr(reference) => reference.expr()?,
            ast::Expr::FieldExpr(field) => {
                path.push(Step::Field(field.name_ref()?.syntax().text().to_string()));
                field.expr()?
            }
            ast::Expr::IndexExpr(index) => {
                let position = index.index()?.syntax().text().to_string();
                path.push(Step::Index(position.parse().ok()?));
                index.base()?
            }
            base => {
                if path.is_empty() {
                    return unprojected();
                }
                path.reverse();
                return Some((base.syntax().text().to_string(), path));
            }
        };
    }
}
