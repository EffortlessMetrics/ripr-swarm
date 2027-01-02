//! #21814: inputs that tell the changed condition from the one it replaced.
//!
//! The seam holds only the changed comparison, so a stub writes the value on
//! its boundary: `11 <= value` suggests `value = 11`. That value separates
//! `<=` from `<`, but a moved limit needs a value between the two limits
//! (`10 <= value` to `11 <= value` differ only at 10), and an added
//! `if value < 0` needs a value that satisfies it. When the caller names the
//! old condition (`ripr agent stub --was`), this module evaluates both
//! conditions and keeps only values where they differ.
//!
//! - The old condition is a comparison, or `false`/`true` when there was none:
//!   an added guard or `||` operand was `false`, an added `&&` operand `true`.
//! - Integers only. Both conditions are step functions of the compared value,
//!   so trying each limit and its neighbors finds a separating value when
//!   the parameter's type has one, and proves there is none otherwise.
//! - The new boundary is tried first and keeps today's text, so an edit that
//!   it does separate (`>` to `>=`) reads exactly as without `--was`.
//! - When no value can be written, the fill-in label states the condition.
//!   When the two conditions cannot be compared, it says that instead of
//!   naming the new boundary.

use super::super::facts::rust_source_text;
use super::super::seams::{RepoSeam, SeamKind};
use super::super::syntax::fn_signature::{
    ComparisonFact, OwnerSignature, single_comparison, single_logical,
};
use super::super::syntax::parse_clean_source_file;
use super::length_inputs::{self, MAX_LENGTH, Side};
use super::match_inputs::parse_integer;
use super::{boundary_names_hold, is_integer_type, one_line};
use ra_ap_syntax::ast::{self, HasArgList, HasAttrs, HasGenericArgs};
use ra_ap_syntax::{AstNode, TextSize};

/// One way to tell the changed condition from the old one.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Separation {
    /// `(parameter, value)` for each input the comparison decides; empty when
    /// none can be written.
    pub(super) inputs: Vec<(String, String)>,
    /// What the inputs must satisfy, for a fill-in label.
    pub(super) condition: Condition,
    /// How the `expected` label names the old behavior.
    pub(super) old: String,
}

/// A condition the test's inputs must meet, as code plus what it must be.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Condition {
    /// `code` holds there, and `why` says which conditions differ.
    Holds { code: String, why: String },
    /// `code` is true (or false).
    Is { code: String, value: bool },
    /// Plain text that names both conditions.
    Text(String),
}

impl Condition {
    /// The condition as it reads after "so that" or "when".
    pub(super) fn text(&self) -> String {
        match self {
            Self::Holds { code, why } => format!("{code} ({why})"),
            Self::Is { code, value } => format!("`{code}` is {value}"),
            Self::Text(text) => text.clone(),
        }
    }

    /// The code to respell on a receiver binding, and the words after it.
    pub(super) fn code(&self) -> Option<(&str, String)> {
        match self {
            Self::Holds { code, .. } => Some((code, String::new())),
            Self::Is { code, value } => Some((code, format!(" is {value}"))),
            Self::Text(_) => None,
        }
    }
}

/// What comparing the changed condition with the old one established.
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Comparison {
    /// Every separation found, best first. `None` stands for the new
    /// boundary, which the stub already writes.
    Differ(Vec<Option<Separation>>),
    /// The two conditions agree for every integer input.
    Same,
}

/// The old condition, as far as this module reads it.
enum Old {
    Always(bool),
    Compares(ComparisonFact),
    Other,
}

impl Old {
    fn read(text: &str) -> Self {
        match text.trim() {
            "true" => Self::Always(true),
            "false" => Self::Always(false),
            text => single_comparison(text).map_or(Self::Other, Self::Compares),
        }
    }
}

/// `x.is_empty()` or its negation as a comparison of `x.len()` with zero, for
/// a parameter whose type is known to agree on the two.
fn length_of_empty(
    text: &str,
    seam: &RepoSeam,
    signature: &OwnerSignature,
    source: &str,
) -> Option<ComparisonFact> {
    let text = text.trim();
    let (text, op) = match text.strip_prefix('!') {
        Some(rest) => (rest, "!="),
        None => (text, "=="),
    };
    let (receiver, method) = plain_call(&parse_condition(text)?)?;
    let length = format!("{}.len()", receiver.syntax().text());
    (method == "is_empty" && is_std_length(&length, seam, signature, source))
        .then(|| single_comparison(&format!("{length} {op} 0")))
        .flatten()
}

/// The receiver and the method of a call without arguments.
fn plain_call(expr: &ast::Expr) -> Option<(ast::Expr, String)> {
    let ast::Expr::MethodCallExpr(call) = expr else {
        return None;
    };
    let plain = call.generic_arg_list().is_none() && call.arg_list()?.args().next().is_none();
    plain.then(|| Some((call.receiver()?, call.name_ref()?.text().to_string())))?
}

/// Whether `text` is the length of a standard string or collection parameter,
/// or of a standard view of one. Another type may give `len` any meaning.
fn is_std_length(text: &str, seam: &RepoSeam, signature: &OwnerSignature, source: &str) -> bool {
    const VIEWS: [&str; 8] = [
        "as_bytes", "as_str", "bytes", "chars", "iter", "lines", "trim", "as_slice",
    ];
    const TYPES: [&str; 9] = [
        "str",
        "String",
        "Vec",
        "VecDeque",
        "HashMap",
        "BTreeMap",
        "HashSet",
        "BTreeSet",
        "BinaryHeap",
    ];
    let Some((mut receiver, method)) = parse_condition(text).as_ref().and_then(plain_call) else {
        return false;
    };
    if !matches!(method.as_str(), "len" | "count") {
        return false;
    }
    while let Some((inner, view)) = plain_call(&receiver) {
        if !VIEWS.contains(&view.as_str()) {
            return false;
        }
        receiver = inner;
    }
    let name = receiver.syntax().text().to_string();
    signature
        .params
        .iter()
        .filter(|param| param.name.as_deref() == Some(name.as_str()))
        .any(|param| {
            let ty = param.ty.trim().trim_start_matches('&').trim_start();
            let ty = match ty.strip_prefix('\'') {
                Some(rest) => rest.split_once(' ').map_or("", |(_, ty)| ty),
                None => ty,
            };
            let ty = ty.trim_start().strip_prefix("mut ").unwrap_or(ty).trim();
            let head = ty.split('<').next().unwrap_or(ty).trim();
            let own_type = || {
                parse_clean_source_file(source).is_none_or(|parse| {
                    parse.tree().syntax().descendants().any(|node| {
                        let import = ast::Use::cast(node.clone()).and_then(|it| it.use_tree());
                        if let Some(path) = import.map(|tree| tree.to_string()) {
                            let root = path.split("::").next();
                            // A glob may bring in a type of this name, unless
                            // it is in a module the function is not in.
                            let glob = head != "str"
                                && path.contains('*')
                                && node.parent().is_some_and(|scope| {
                                    let range = scope.text_range();
                                    usize::from(range.start()) <= seam.byte_offset()
                                        && seam.byte_offset() < usize::from(range.end())
                                });
                            return !matches!(root, Some("std" | "alloc" | "core"))
                                && (glob || !super::word_offsets(&path, head).is_empty());
                        }
                        ast::Name::cast(node).is_some_and(|declared| declared.text() == head)
                    })
                })
            };
            ty.starts_with('[') || (TYPES.contains(&head) && !own_type())
        })
        && boundary_names_hold(source, seam.byte_offset(), &name, "0")
}

/// Whether `text` is one expression `--was` can hold: it parses on its own,
/// so a stray `{` or a second statement is refused before it reaches a label.
pub(crate) fn is_condition(text: &str) -> bool {
    parse_condition(text).is_some()
}

/// `text` as one expression.
pub(super) fn parse_condition(text: &str) -> Option<ast::Expr> {
    let parse = parse_clean_source_file(&format!("fn ripr_probe() {{ let _ = {text}; }}"))?;
    let function = parse.tree().syntax().children().find_map(ast::Fn::cast)?;
    let list = function.body()?.stmt_list()?;
    let mut statements = list.statements();
    let ast::Stmt::LetStmt(statement) = statements.next()? else {
        return None;
    };
    (statements.next().is_none() && list.tail_expr().is_none())
        .then(|| statement.initializer())
        .flatten()
}

/// Compare the seam's condition with `was`, the condition it replaced.
/// `None` for a seam that is not a comparison or boolean condition.
pub(super) fn compare(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    source: &str,
    was: &str,
) -> Option<Comparison> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let new = shown(seam_condition(seam));
    // The source text, not `new`: a literal's own spaces count.
    if squash(seam_condition(seam)) == squash(was) {
        return Some(Comparison::Same);
    }
    let old = match Old::read(was) {
        Old::Other => {
            length_of_empty(was, seam, signature, source).map_or(Old::Other, Old::Compares)
        }
        old => old,
    };
    let Some(comparison) = single_comparison(seam.expression()) else {
        // The stub writes no value for a condition that is no comparison, but
        // it can still be another spelling of the old one.
        if let (Some(empty), Old::Compares(before)) =
            (length_of_empty(&new, seam, signature, source), &old)
        {
            let (sides, before_sides) = sides(seam, signature, source, &empty, Some(before));
            let question = Question {
                new: &new,
                was: Some(was),
                old: Truth::Compares {
                    op: Op::read(&before.op)?,
                    sides: before_sides?,
                },
                others: Vec::new(),
            };
            if question.answer(&empty, sides) == Comparison::Same {
                return Some(Comparison::Same);
            }
        }
        return Some(Comparison::Differ(vec![logical(seam, &new, was, &old)]));
    };
    let others = integers_near(seam, source);
    let Old::Compares(old_comparison) = &old else {
        let Old::Always(value) = old else {
            return Some(Comparison::Differ(vec![Some(unread(&new, was))]));
        };
        let sides = sides(seam, signature, source, &comparison, None);
        let question = Question {
            new: &new,
            was: None,
            old: Truth::Always(value),
            others,
        };
        return Some(question.answer(&comparison, sides.0));
    };
    let (new_sides, old_sides) = sides(seam, signature, source, &comparison, Some(old_comparison));
    let question = Question {
        new: &new,
        was: Some(was),
        old: Truth::Compares {
            op: Op::read(&old_comparison.op)?,
            sides: old_sides?,
        },
        others,
    };
    Some(question.answer(&comparison, new_sides))
}

/// The seam's condition without a leading `if`.
fn seam_condition(seam: &RepoSeam) -> &str {
    let text = seam.expression().trim();
    text.strip_prefix("if ").unwrap_or(text).trim()
}

/// What `was` was compared with, when that need not be what changed: one part
/// of a longer condition, or the whole of one that only gained a part.
pub(crate) fn was_scope(seam: &RepoSeam, source: &str, was: &str) -> Option<String> {
    if seam.kind() != SeamKind::PredicateBoundary {
        return None;
    }
    let code = shown(seam_condition(seam));
    let (is_part, is_compound) = super::expected_value::logical_extent(seam, source)
        .unwrap_or((false, code.contains("&&") || code.contains("||")));
    let was = was.trim();
    if is_part {
        return Some(format!(
            "note: --was was compared with `{code}` only, one part of a longer condition. If another part changed, select that part or the whole condition with --seam-id"
        ));
    }
    (is_compound && matches!(was, "true" | "false")).then(|| {
        format!(
            "note: --was {was} says that all of `{code}` is new. If the change added only a part of it, pass the old condition itself"
        )
    })
}

/// The seam and the condition it replaced stated without a value, for inputs
/// that something else in the condition reads as well.
pub(super) fn stated(seam: &RepoSeam, was: &str) -> Separation {
    let new = shown(seam_condition(seam));
    match Old::read(was) {
        Old::Always(value) => Separation {
            inputs: Vec::new(),
            condition: Condition::Is {
                code: new,
                value: !value,
            },
            old: "without this condition".to_string(),
        },
        Old::Compares(_) | Old::Other => unread(&new, was),
    }
}

/// A separation for two conditions this module cannot compare.
fn unread(new: &str, was: &str) -> Separation {
    Separation {
        inputs: Vec::new(),
        condition: Condition::Text(format!(
            "`{new}` and the old `{}` give different results",
            shown(was)
        )),
        old: format!("with the old `{}`", shown(was)),
    }
}

/// A seam that is not one comparison: a whole `a && b`, or a boolean call.
/// `None` keeps today's text, which is right when only the `&&` or `||`
/// changed.
fn logical(seam: &RepoSeam, new: &str, was: &str, old: &Old) -> Option<Separation> {
    if let Old::Always(_) = old {
        return Some(stated(seam, was));
    }
    if let (Some(now), Some(before)) = (single_logical(seam.expression()), single_logical(was))
        && now.op != before.op
        && squash(&now.lhs) == squash(&before.lhs)
        && squash(&now.rhs) == squash(&before.rhs)
    {
        return None;
    }
    Some(unread(new, was))
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Op {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
}

impl Op {
    fn read(text: &str) -> Option<Self> {
        Some(match text {
            "<" => Self::Lt,
            "<=" => Self::Le,
            ">" => Self::Gt,
            ">=" => Self::Ge,
            "==" => Self::Eq,
            "!=" => Self::Ne,
            _ => return None,
        })
    }

    fn swapped(self) -> Self {
        match self {
            Self::Lt => Self::Gt,
            Self::Le => Self::Ge,
            Self::Gt => Self::Lt,
            Self::Ge => Self::Le,
            other => other,
        }
    }

    fn holds(self, left: i128, right: i128) -> bool {
        match self {
            Self::Lt => left < right,
            Self::Le => left <= right,
            Self::Gt => left > right,
            Self::Ge => left >= right,
            Self::Eq => left == right,
            Self::Ne => left != right,
        }
    }
}

/// One operand of a comparison.
#[derive(Clone, Debug, PartialEq)]
enum Operand {
    /// An integer parameter, with the range of its type.
    Param {
        name: String,
        range: (i128, i128),
    },
    /// The length of a `&str` parameter, in characters or in bytes. The two
    /// units differ for some strings, so neither stands for the other.
    Length {
        name: String,
        chars: bool,
    },
    Number(i128),
    /// A constant by name, with its value when this file shows it.
    Const {
        name: String,
        value: Option<i128>,
    },
    /// The length of another standard string or collection, by its text.
    Count(String),
    /// Anything else, by its text.
    Text(String),
}

impl Operand {
    fn number(&self) -> Option<i128> {
        match self {
            Self::Number(value) => Some(*value),
            Self::Const { value, .. } => *value,
            _ => None,
        }
    }

    fn range(&self) -> (i128, i128) {
        match self {
            Self::Param { range, .. } => *range,
            Self::Length { .. } => (0, MAX_LENGTH),
            Self::Count(_) => (0, i128::MAX),
            _ => (i128::MIN, i128::MAX),
        }
    }

    fn writable(&self) -> bool {
        matches!(self, Self::Param { .. } | Self::Length { .. })
    }
}

type Sides = (Operand, Operand);

fn sides(
    seam: &RepoSeam,
    signature: &OwnerSignature,
    source: &str,
    new: &ComparisonFact,
    old: Option<&ComparisonFact>,
) -> (Sides, Option<Sides>) {
    let mut texts = vec![new.lhs.as_str(), new.rhs.as_str()];
    if let Some(old) = old {
        texts.extend([old.lhs.as_str(), old.rhs.as_str()]);
    }
    let read = length_inputs::sides_of(seam, signature, source, &texts);
    let mut operands = texts.iter().zip(read).map(|(text, side)| {
        let text = text.trim();
        let param = signature
            .params
            .iter()
            .find(|param| param.name.as_deref() == Some(text) && is_integer_type(&param.ty))
            // A rebound name holds another value, maybe outside the type.
            .filter(|_| boundary_names_hold(source, seam.byte_offset(), text, "0"));
        if let Some(param) = param {
            return Operand::Param {
                name: text.to_string(),
                range: type_range(param.ty.trim()),
            };
        }
        if let Some(value) = parse_integer(text) {
            return Operand::Number(value);
        }
        let named = text.starts_with(|c: char| c.is_ascii_uppercase())
            && text
                .chars()
                .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
        match side {
            Some(Side::Length { param, chars }) => Operand::Length { name: param, chars },
            Some(Side::Number(value)) if named => Operand::Const {
                name: text.to_string(),
                value: Some(value),
            },
            _ if named => Operand::Const {
                name: text.to_string(),
                value: type_bound(source, seam.byte_offset(), text),
            },
            _ if is_std_length(text, seam, signature, source) => Operand::Count(squash(text)),
            _ => Operand::Text(squash(text)),
        }
    });
    let mut pair = || Some((operands.next()?, operands.next()?));
    let unknown = || Operand::Text(String::new());
    let new = pair().unwrap_or_else(|| (unknown(), unknown()));
    (new, pair())
}

/// The integer literals of the function around the seam, few enough to try.
fn integers_near(seam: &RepoSeam, source: &str) -> Vec<i128> {
    let source = rust_source_text(source.as_bytes());
    let numbers = || {
        let file = parse_clean_source_file(source.text.as_ref())?.tree();
        let offset = TextSize::try_from(seam.byte_offset()).ok()?;
        let owner = file
            .syntax()
            .descendants()
            .filter_map(ast::Fn::cast)
            .filter(|function| function.syntax().text_range().contains(offset))
            .max_by_key(|function| function.syntax().text_range().start())?;
        let mut numbers = Vec::new();
        for literal in owner
            .body()?
            .syntax()
            .descendants()
            .filter_map(ast::Literal::cast)
        {
            let Some(value) = parse_integer(&literal.syntax().text().to_string()) else {
                continue;
            };
            let negative = literal
                .syntax()
                .parent()
                .and_then(ast::PrefixExpr::cast)
                .is_some_and(|prefix| prefix.op_kind() == Some(ast::UnaryOp::Neg));
            let value = if negative { -value } else { value };
            if !numbers.contains(&value) {
                numbers.push(value);
            }
        }
        Some(numbers)
    };
    let mut numbers = numbers().unwrap_or_default();
    numbers.truncate(8);
    numbers
}

/// The value of a constant declared beside the function as `u8::MAX` or
/// another end of an integer type: there is no value past it to suggest.
fn type_bound(source: &str, offset: usize, name: &str) -> Option<i128> {
    let file = parse_clean_source_file(source)?.tree();
    let offset = TextSize::try_from(offset).ok()?;
    // Another item of that name, an import or a macro may be what is read.
    let mut named = file
        .syntax()
        .descendants_with_tokens()
        .filter_map(|element| element.into_token())
        .filter(|token| token.text() == name)
        .filter_map(|token| token.parent())
        .filter(|parent| !ast::NameRef::can_cast(parent.kind()) || in_use(parent));
    let (Some(declared), None) = (named.next(), named.next()) else {
        return None;
    };
    let item = declared.parent().and_then(ast::Const::cast)?;
    let around = item.syntax().parent()?;
    let owner = file
        .syntax()
        .descendants()
        .filter_map(ast::Fn::cast)
        .filter(|function| function.syntax().text_range().contains(offset))
        .max_by_key(|function| function.syntax().text_range().start())?;
    let module = owner.syntax().ancestors().skip(1).find(|node| {
        ast::SourceFile::can_cast(node.kind()) || ast::ItemList::can_cast(node.kind())
    })?;
    if around != module || item.attrs().next().is_some() {
        return None;
    }
    let text = super::spaced_tokens(item.body()?.syntax());
    let (ty, end) = text.split_once(" :: ")?;
    let range = is_integer_type(ty).then(|| type_range(ty))?;
    match end {
        "MIN" => Some(range.0),
        // `type_range` stops short of this one.
        "MAX" if ty != "u128" => Some(range.1),
        _ => None,
    }
}

fn in_use(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.ancestors()
        .any(|parent| ast::Use::can_cast(parent.kind()))
}

/// The values of an integer type. `isize` and `usize` read as 64-bit, and the
/// upper half of `u128` is out of reach, so finding no candidate proves nothing there.
pub(super) fn type_range(ty: &str) -> (i128, i128) {
    match ty {
        "u8" => (0, u8::MAX.into()),
        "u16" => (0, u16::MAX.into()),
        "u32" => (0, u32::MAX.into()),
        "u64" | "usize" => (0, u64::MAX.into()),
        "u128" => (0, i128::MAX),
        "i8" => (i8::MIN.into(), i8::MAX.into()),
        "i16" => (i16::MIN.into(), i16::MAX.into()),
        "i32" => (i32::MIN.into(), i32::MAX.into()),
        "i64" | "isize" => (i64::MIN.into(), i64::MAX.into()),
        _ => (i128::MIN, i128::MAX),
    }
}

enum Truth {
    Always(bool),
    Compares { op: Op, sides: Sides },
}

struct Question<'a> {
    new: &'a str,
    /// The old condition's text; `None` when there was no condition.
    was: Option<&'a str>,
    old: Truth,
    /// Integers the function reads elsewhere. An earlier branch may answer
    /// for every value near the changed limits, and not past its own.
    others: Vec<i128>,
}

/// The two operands of the changed comparison, the free one first.
struct Pair {
    left: Operand,
    left_text: String,
    right: Operand,
    right_text: String,
    op: Op,
}

impl Question<'_> {
    fn answer(&self, comparison: &ComparisonFact, sides: Sides) -> Comparison {
        self.solve(comparison, sides)
            .unwrap_or_else(|| Comparison::Differ(vec![Some(self.undecided())]))
    }

    /// The separation stated without a value.
    fn undecided(&self) -> Separation {
        match (self.was, &self.old) {
            (Some(was), _) => unread(self.new, was),
            (None, Truth::Always(value)) => self.separation(
                Vec::new(),
                Condition::Is {
                    code: self.new.to_string(),
                    value: !value,
                },
            ),
            (None, Truth::Compares { .. }) => unread(self.new, self.new),
        }
    }

    fn separation(&self, inputs: Vec<(String, String)>, condition: Condition) -> Separation {
        Separation {
            inputs,
            condition,
            old: self.was.map_or_else(
                || "without this condition".to_string(),
                |was| format!("with the old `{}`", shown(was)),
            ),
        }
    }

    fn solve(&self, comparison: &ComparisonFact, sides: Sides) -> Option<Comparison> {
        let op = Op::read(&comparison.op)?;
        let text = |text: &str| shown(text.trim());
        // The compared quantity goes left: `10 <= value` reads `value >= 10`.
        let pair = if sides.0.number().is_some() || matches!(sides.0, Operand::Const { .. }) {
            Pair {
                left: sides.1,
                left_text: text(&comparison.rhs),
                right: sides.0,
                right_text: text(&comparison.lhs),
                op: op.swapped(),
            }
        } else {
            Pair {
                left: sides.0,
                left_text: text(&comparison.lhs),
                right: sides.1,
                right_text: text(&comparison.rhs),
                op,
            }
        };
        if pair.left.number().is_some() {
            return None;
        }
        let points = match pair.right.number() {
            Some(limit) => self.against_number(&pair, limit)?,
            None => self.against_operand(&pair)?,
        };
        if points.is_empty() {
            return Some(Comparison::Same);
        }
        Some(Comparison::Differ(points))
    }

    /// The old condition read as `quantity OP other` for `quantity`.
    fn old_about(&self, quantity: &Operand) -> Option<(Op, &Operand)> {
        match &self.old {
            Truth::Compares { op, sides } if sides.0 == *quantity => Some((*op, &sides.1)),
            Truth::Compares { op, sides } if sides.1 == *quantity => Some((op.swapped(), &sides.0)),
            _ => None,
        }
    }

    /// `quantity OP number` against an old limit on the same quantity.
    fn against_number(&self, pair: &Pair, limit: i128) -> Option<Vec<Option<Separation>>> {
        let old: Box<dyn Fn(i128) -> bool> = match &self.old {
            Truth::Always(value) => {
                let value = *value;
                Box::new(move |_| value)
            }
            Truth::Compares { .. } => {
                let (op, other) = self.old_about(&pair.left)?;
                let old_limit = other.number()?;
                Box::new(move |value| op.holds(value, old_limit))
            }
        };
        let old_limit = self
            .old_about(&pair.left)
            .and_then(|(_, other)| other.number());
        let (low, high) = match &pair.left {
            // The type is out of sight, so only what lies between the two
            // limits is known to be a value of it.
            Operand::Text(_) => {
                let old = old_limit.unwrap_or(limit);
                (limit.min(old), limit.max(old))
            }
            left => left.range(),
        };
        let mut points = Vec::new();
        let mut seen = Vec::new();
        let limits = [Some(limit), old_limit];
        // Two steps away helps where the results meet beside the limit:
        // `v` and `v * v` are the same at 1 and at 0.
        let neighbors = [-1, 1, -2, 2]
            .into_iter()
            .flat_map(|step| limits.map(|at| at.and_then(|at| at.checked_add(step))));
        let others = self
            .others
            .iter()
            .flat_map(|at| [Some(*at), at.checked_sub(1), at.checked_add(1)]);
        for value in limits.into_iter().chain(neighbors).chain(others).flatten() {
            if seen.contains(&value)
                || value < low
                || value > high
                || pair.op.holds(value, limit) == old(value)
            {
                continue;
            }
            seen.push(value);
            // The boundary the stub already writes, when it can spell it.
            if value == limit
                && old_limit.is_none_or(|old| old == limit)
                && !pair.right_text.contains(['x', 'o', 'b'])
            {
                points.push(None);
                continue;
            }
            let spelled = match &pair.right {
                Operand::Const { name, .. } if value.checked_sub(limit) == Some(1) => {
                    if old_limit == Some(value) {
                        value.to_string()
                    } else {
                        format!("{name} + 1")
                    }
                }
                Operand::Const { name, .. } if limit.checked_sub(value) == Some(1) => {
                    if old_limit == Some(value) {
                        value.to_string()
                    } else {
                        format!("{name} - 1")
                    }
                }
                _ => value.to_string(),
            };
            let inputs = match &pair.left {
                Operand::Param { name, .. } => vec![(name.clone(), spelled.clone())],
                Operand::Length { name, .. } => vec![(name.clone(), string_of(value, "x"))],
                _ => writable_inputs_for_compared_quantity(&pair.left_text, value)
                    .unwrap_or_default(),
            };
            points.push(Some(self.separation(
                inputs,
                self.condition(format!("{} == {spelled}", pair.left_text)),
            )));
        }
        // `u128` has values past the ones tried, and all of them read alike.
        if points.is_empty()
            && matches!(&pair.left, Operand::Param { range, .. } if *range == type_range("u128"))
        {
            let far = |op: Op| matches!(op, Op::Gt | Op::Ge | Op::Ne);
            let old_far = match &self.old {
                Truth::Always(value) => *value,
                Truth::Compares { .. } => far(self.old_about(&pair.left)?.0),
            };
            if far(pair.op) != old_far {
                return None;
            }
        }
        // So does a value past the limits, when it exists in that type.
        if points.is_empty()
            && matches!(pair.left, Operand::Count(_) | Operand::Text(_))
            && [limit, old_limit.unwrap_or(limit)]
                .into_iter()
                .flat_map(|at| [at.checked_sub(1), at.checked_add(1)])
                .flatten()
                .filter(|value| *value >= pair.left.range().0)
                .any(|value| pair.op.holds(value, limit) != old(value))
        {
            return None;
        }
        // A length past what a stub writes out may still separate them.
        if points.is_empty() && matches!(pair.left, Operand::Length { .. }) {
            let beyond = |at: i128| at.checked_add(1).is_some_and(|next| next > MAX_LENGTH);
            if beyond(limit) || old_limit.is_some_and(beyond) {
                return None;
            }
        }
        Some(points)
    }

    /// `quantity OP other`, where `other` has no known value.
    fn against_operand(&self, pair: &Pair) -> Option<Vec<Option<Separation>>> {
        // `v < v` has one input, not the two that follow.
        if pair.left == pair.right {
            return None;
        }
        let old: Box<dyn Fn(i128, i128) -> bool> = match &self.old {
            Truth::Always(value) => {
                let value = *value;
                Box::new(move |_, _| value)
            }
            Truth::Compares { .. } => match self.old_about(&pair.left) {
                Some((op, other)) if *other == pair.right => {
                    Box::new(move |left, right| op.holds(left, right))
                }
                Some((op, other)) => {
                    let number = other.number().filter(|_| pair.right.writable())?;
                    return self.two_inputs(pair, number, |left, _| op.holds(left, number));
                }
                None => {
                    let (op, other) = self.old_about(&pair.right)?;
                    let number = other.number()?;
                    return self.two_inputs(pair, number, |_, right| op.holds(right, number));
                }
            },
        };
        let mut points = Vec::new();
        for (offset, relation) in [(0, "=="), (-1, "<"), (1, ">")] {
            if pair.op.holds(offset, 0) == old(offset, 0) {
                continue;
            }
            // The boundary the stub writes gives a value to the parameter only,
            // so it separates nothing when the other side is a local.
            let local = matches!(
                (&pair.left, &pair.right),
                (Operand::Param { .. }, Operand::Text(text)) | (Operand::Text(text), Operand::Param { .. })
                    if text.chars().all(|c| c.is_alphanumeric() || c == '_')
            );
            if offset == 0 && !local {
                points.push(None);
                continue;
            }
            let inputs = match (&pair.left, &pair.right) {
                (
                    Operand::Param { name, range },
                    Operand::Param {
                        name: other,
                        range: same,
                    },
                ) if range == same => {
                    vec![
                        (name.clone(), (100 + offset).to_string()),
                        (other.clone(), "100".to_string()),
                    ]
                }
                (Operand::Length { name, .. }, Operand::Length { name: other, .. })
                    if name != other =>
                {
                    vec![
                        (name.clone(), string_of(2 + offset, "ab")),
                        (other.clone(), string_of(2, "cd")),
                    ]
                }
                (Operand::Param { name, .. }, Operand::Const { name: limit, .. }) => {
                    let sign = if offset < 0 { '-' } else { '+' };
                    vec![(name.clone(), format!("{limit} {sign} 1"))]
                }
                _ => Vec::new(),
            };
            points.push(Some(self.separation(
                inputs,
                self.condition(format!("{} {relation} {}", pair.left_text, pair.right_text)),
            )));
        }
        Some(points)
    }

    /// Two integer parameters compared with each other, where the old
    /// condition compared one of them with `number`.
    fn two_inputs(
        &self,
        pair: &Pair,
        number: i128,
        old: impl Fn(i128, i128) -> bool,
    ) -> Option<Vec<Option<Separation>>> {
        let (
            Operand::Param { name, range },
            Operand::Param {
                name: other,
                range: same,
            },
        ) = (&pair.left, &pair.right)
        else {
            return None;
        };
        if range != same {
            return None;
        }
        // The pair the stub writes today comes first and keeps its text. The
        // others stay candidates, for when another operand decides that one.
        let written = (pair.op.holds(100, 100) != old(100, 100)).then_some(None);
        let around = (-2..=2)
            .filter_map(|step| number.checked_add(step))
            .filter(|value| (range.0..=range.1).contains(value))
            .collect::<Vec<_>>();
        let others = around
            .iter()
            .flat_map(|left| around.iter().map(move |right| (*left, *right)))
            .filter(|(left, right)| pair.op.holds(*left, *right) != old(*left, *right))
            .map(|(left, right)| {
                Some(self.separation(
                    vec![
                        (name.clone(), left.to_string()),
                        (other.clone(), right.to_string()),
                    ],
                    self.condition(format!(
                        "{} == {left} and {} == {right}",
                        pair.left_text, pair.right_text
                    )),
                ))
            });
        let points = written.into_iter().chain(others).collect::<Vec<_>>();
        (!points.is_empty()).then_some(points)
    }

    fn condition(&self, code: String) -> Condition {
        match self.was {
            Some(was) => Condition::Holds {
                code,
                why: format!("where `{}` and the old `{}` differ", self.new, shown(was)),
            },
            None => Condition::Is {
                code: self.new.to_string(),
                value: matches!(self.old, Truth::Always(false)),
            },
        }
    }
}

/// Concrete owner-parameter inputs that make a compared quantity equal to
/// `separating_value`, when the quantity is `param.len()` or a simple
/// `param +/- <integer>`.
pub(super) fn writable_inputs_for_compared_quantity(
    compared: &str,
    separating_value: i128,
) -> Option<Vec<(String, String)>> {
    let compared = squash(compared);
    if let Some(receiver) = compared.strip_suffix(".len()") {
        let receiver = receiver.trim();
        return (!receiver.is_empty())
            .then(|| vec![(receiver.to_string(), string_of(separating_value, "x"))]);
    }
    let expr = parse_condition(&compared)?;
    match expr {
        ast::Expr::PathExpr(path) => {
            let name = path.syntax().text().to_string();
            (name
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_lowercase()))
            .then(|| vec![(name, separating_value.to_string())])
        }
        ast::Expr::BinExpr(binary) => {
            let op = binary.op_token()?;
            let lhs = binary.lhs()?.syntax().text().to_string();
            let rhs = binary.rhs()?.syntax().text().to_string();
            let offset = rhs.trim().replace('_', "").parse::<i128>().ok()?;
            let param = lhs.trim();
            if !param
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_lowercase())
            {
                return None;
            }
            let value = match op.text() {
                "+" => separating_value.checked_sub(offset)?,
                "-" => separating_value.checked_add(offset)?,
                _ => return None,
            };
            Some(vec![(param.to_string(), value.to_string())])
        }
        _ => None,
    }
}

/// A string literal of `length` characters, repeating `pattern`.
fn string_of(length: i128, pattern: &str) -> String {
    let length = usize::try_from(length).unwrap_or(0);
    let text = pattern.chars().cycle().take(length).collect::<String>();
    format!("\"{text}\"")
}

/// `text` on one line. Text that is on one already keeps a literal's spaces.
fn shown(text: &str) -> String {
    let text = text.trim();
    if text.contains(['\n', '\r']) {
        one_line(text)
    } else {
        text.to_string()
    }
}

/// `text` with one space between tokens. A literal keeps its own spaces, and
/// parentheses around the whole do not count.
fn squash(text: &str) -> String {
    let Some(mut expr) = parse_condition(text) else {
        return text.trim().to_string();
    };
    while let ast::Expr::ParenExpr(paren) = &expr {
        let Some(inner) = paren.expr() else { break };
        expr = inner;
    }
    super::spaced_tokens(expr.syntax())
}
