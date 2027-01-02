//! #20337: evaluate an owner that hands its literals to std methods or to
//! `format!` (`v.iter().copied().take(3).collect()`, `s.replace('y', "")`,
//! `n.checked_mul(3)`, `format!("{n:>4}")`) on both versions of a change.
//!
//! `take(2)` raised to `take(3)` under `assert_eq!(f(&[1]), vec![1])` passes on
//! both versions: a one-element slice has no second element for either limit
//! to cut. The integer fold reads no slice, string or `Option`, so the exact
//! pin kept its credit. This module runs the owner's body on the values the
//! test spells, once per version.
//!
//! The reading holds only when every mention of the owner in the code of every
//! related test that names it is a call whose arguments are read, both
//! versions return the same value at each of those calls, and some sample
//! input makes them return different ones. The last condition leaves an
//! equivalent rewrite alone. Anything not listed here (another method, a
//! generic parameter, a float, a value that may panic) is not evaluated and
//! leaves the finding as it was, so the reading can only withhold credit.

mod format_spec;
mod methods;

use super::let_bound_argument::name_offsets;
use super::{body_declares_same_name_fn, declared_integer_range, let_initializer_at};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::syntax::{constant_table_column, parse_clean_source_file_memoized};
use crate::analysis::value_resolution::test_has_one_immutable_let_before;
use ra_ap_syntax::{
    AstNode, AstToken, SyntaxNode,
    ast::{self, HasArgList, HasAttrs, HasGenericArgs, HasGenericParams, HasModuleItem, HasName},
};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

/// Expressions and test bindings nested deeper than this are not read.
const MAX_DEPTH: usize = 32;
/// The longest list or text an evaluation builds.
const MAX_LENGTH: usize = 2048;
/// How many sample calls the search for a separating input makes.
const MAX_SAMPLES: usize = 2048;

/// The integer types evaluated here.
const INTEGER_TYPES: [&str; 10] = [
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize",
];

/// Whether no related test can see the change because the owner, which passes
/// values through std methods or `format!`, returns the same value on both
/// versions at every call the tests make. `source` gives the text of an
/// indexed file; it is asked for last, for the owner's file and the tests'.
pub(in crate::analysis) fn std_call_change_is_invisible<'s>(
    owner: &FunctionSummary,
    (before, after): (&str, &str),
    tests: &[&TestSummary],
    source: impl Fn(&Path) -> Option<&'s str>,
) -> bool {
    let current = owner.body.as_str();
    if before == after || current.matches(after).count() != 1 {
        return false;
    }
    let baseline = current.replacen(after, before, 1);
    let Some((changed, unchanged)) = Version::read(current).zip(Version::read(&baseline)) else {
        return false;
    };
    if !changed.calls_std() && !unchanged.calls_std() {
        return false;
    }
    let mut calls = Vec::new();
    for test in tests {
        let Some(found) = owner_calls(test, &owner.name, &changed.parameters) else {
            return false;
        };
        calls.extend(found);
    }
    !calls.is_empty()
        && calls.iter().all(|arguments| {
            let value = changed.at(arguments);
            value.is_some() && value == unchanged.at(arguments)
        })
        && some_input_separates(&changed, &unchanged, &[current, &baseline])
        && std::iter::once((&owner.file, current))
            .chain(tests.iter().map(|test| (&test.file, test.body.as_str())))
            .all(|(file, body)| source(file).is_some_and(|text| !rebinds_a_read_name(text, body)))
}

/// #23192: [`std_call_change_is_invisible`] for an owner of integers and at
/// least one `bool`, which neither that evaluation (it runs no `if`) nor the
/// integer fold (it takes no `bool`) reads. `agree` runs both versions of the
/// owner at one call, a `bool` as `1` or `0`, and says whether they return one
/// value; `None` when either does not complete.
pub(in crate::analysis) fn flagged_change_is_invisible<'s>(
    owner: &FunctionSummary,
    baseline: &str,
    tests: &[&TestSummary],
    source: impl Fn(&Path) -> Option<&'s str>,
    agree: impl Fn(&[i128]) -> Option<bool>,
) -> bool {
    let current = owner.body.as_str();
    let Some(parameters) = Version::read(current).map(|version| version.parameters) else {
        return false;
    };
    if !parameters
        .iter()
        .any(|(_, shape)| matches!(shape, Shape::Bool))
    {
        return false;
    }
    let numbers = |arguments: &[StdValue]| {
        arguments
            .iter()
            .map(|argument| match argument {
                StdValue::Int(integer) => Some(integer.value),
                StdValue::Bool(flag) => Some(i128::from(*flag)),
                _ => None,
            })
            .collect::<Option<Vec<_>>>()
    };
    let agree_at = |arguments: &[StdValue]| agree(&numbers(arguments)?);
    let mut calls = Vec::new();
    for test in tests {
        let Some(found) = owner_calls(test, &owner.name, &parameters) else {
            return false;
        };
        calls.extend(found);
    }
    !calls.is_empty()
        && calls
            .iter()
            .all(|arguments| agree_at(arguments) == Some(true))
        && some_sample(&parameters, &[current, baseline], |arguments| {
            agree_at(arguments) == Some(false)
        })
        && std::iter::once((&owner.file, current))
            .chain(tests.iter().map(|test| (&test.file, test.body.as_str())))
            .all(|(file, body)| source(file).is_some_and(|text| !rebinds_a_read_name(text, body)))
}

/// One evaluated value. References are transparent: `&[1]` and `vec![1]` are
/// one list.
#[derive(Clone, Debug, PartialEq)]
enum StdValue {
    Int(Integer),
    Bool(bool),
    Char(char),
    Text(String),
    List(Vec<StdValue>),
    /// The items an iterator has left. Std has no `take` or `skip` on a list,
    /// so one called there is a trait's own.
    Iter(Vec<StdValue>),
    /// What a `collect` whose target is not spelled gathered. Two of them
    /// compare, but no method reads one: the target decides what it does.
    Collected(Vec<StdValue>),
    Tuple(Vec<StdValue>),
    Maybe(Option<Box<StdValue>>),
    /// `Ok(..)` or `Err(..)`.
    Outcome(bool, Box<StdValue>),
}

impl StdValue {
    /// Whether two results stay different in any collection a bare `collect`
    /// may build: a set drops repeats and order, a map keeps one value a key,
    /// a `String` joins the items.
    fn stays_apart_from(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Collected(these), Self::Collected(those)) => {
                let lacks = |these: &[Self], those: &[Self]| {
                    those
                        .iter()
                        .any(|item| !these.iter().any(|kept| kept.key() == item.key()))
                };
                let joined = methods::concatenated(these);
                (lacks(these, those) || lacks(those, these))
                    && (joined.is_none() || joined != methods::concatenated(those))
            }
            (Self::Maybe(Some(this)), Self::Maybe(Some(that))) => this.stays_apart_from(that),
            (Self::Outcome(ok, this), Self::Outcome(also, that)) if ok == also => {
                this.stays_apart_from(that)
            }
            (Self::List(these), Self::List(those)) | (Self::Tuple(these), Self::Tuple(those))
                if these.len() == those.len() =>
            {
                these
                    .iter()
                    .zip(those)
                    .any(|(this, that)| this.stays_apart_from(that))
            }
            _ => self != other,
        }
    }

    /// What a map would file this item under.
    fn key(&self) -> &Self {
        match self {
            Self::Tuple(items) if items.len() == 2 => &items[0],
            _ => self,
        }
    }
}

/// An integer with its type, `None` while only unsuffixed literals are
/// involved. Two versions of one expression have one type, so equality reads
/// the value alone.
#[derive(Clone, Copy, Debug)]
struct Integer {
    value: i128,
    ty: Option<&'static str>,
}

impl PartialEq for Integer {
    fn eq(&self, other: &Self) -> bool {
        self.value == other.value
    }
}

impl Integer {
    /// `value` when `ty` holds it. An unsuffixed literal takes the type of
    /// what it meets, so nothing bounds it yet. A pointer-sized type is read
    /// only where a 32-bit and a 64-bit target agree.
    fn new(value: i128, ty: Option<&'static str>) -> Option<Self> {
        if let Some(ty) = ty {
            let (low, high) = Self::range(ty)?;
            if !(low..=high).contains(&value) {
                return None;
            }
        }
        Some(Self { value, ty })
    }

    fn range(ty: &str) -> Option<(i128, i128)> {
        declared_integer_range(match ty {
            "usize" => "u32",
            "isize" => "i32",
            _ => ty,
        })
    }
}

fn length(count: usize) -> Option<StdValue> {
    Integer::new(i128::try_from(count).ok()?, Some("usize")).map(StdValue::Int)
}

fn maybe(value: Option<StdValue>) -> StdValue {
    StdValue::Maybe(value.map(Box::new))
}

/// A declared type this module holds values to.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Shape {
    Int(&'static str),
    Bool,
    Char,
    Text,
    /// A list, with its length when an array type fixes it.
    List(Box<Shape>, Option<usize>),
    Maybe(Box<Shape>),
    /// `_`.
    Inferred,
}

impl Shape {
    fn of(ty: &ast::Type) -> Option<Self> {
        match ty {
            ast::Type::ParenType(paren) => Self::of(&paren.ty()?),
            ast::Type::InferType(_) => Some(Self::Inferred),
            ast::Type::RefType(reference) if reference.mut_token().is_none() => {
                Self::of(&reference.ty()?)
            }
            ast::Type::SliceType(slice) => {
                Some(Self::List(Box::new(Self::of(&slice.ty()?)?), None))
            }
            ast::Type::ArrayType(array) => {
                let ast::Expr::Literal(length) = array.const_arg()?.expr()? else {
                    return None;
                };
                let length = methods::count(&literal_value(&length)?)?;
                Some(Self::List(Box::new(Self::of(&array.ty()?)?), Some(length)))
            }
            ast::Type::PathType(path) => {
                let path = path.path()?;
                if path.qualifier().is_some() {
                    return None;
                }
                let segment = path.segment()?;
                let name = segment.name_ref()?.text().to_string();
                let Some(generics) = segment.generic_arg_list() else {
                    return match name.as_str() {
                        "bool" => Some(Self::Bool),
                        "char" => Some(Self::Char),
                        "str" | "String" => Some(Self::Text),
                        _ => INTEGER_TYPES
                            .iter()
                            .find(|known| **known == name)
                            .map(|known| Self::Int(known)),
                    };
                };
                let mut arguments = generics.generic_args();
                let (Some(ast::GenericArg::TypeArg(argument)), None) =
                    (arguments.next(), arguments.next())
                else {
                    return None;
                };
                let inner = Box::new(Self::of(&argument.ty()?)?);
                match name.as_str() {
                    "Vec" => Some(Self::List(inner, None)),
                    "Option" => Some(Self::Maybe(inner)),
                    _ => None,
                }
            }
            _ => None,
        }
    }

    /// `value` as this type, or `None` when it is not one of its values.
    fn hold(&self, value: StdValue) -> Option<StdValue> {
        match (self, value) {
            (Self::Inferred, value) => Some(value),
            (Self::Int(ty), StdValue::Int(integer)) => integer
                .ty
                .is_none_or(|given| given == *ty)
                .then(|| Integer::new(integer.value, Some(ty)))?
                .map(StdValue::Int),
            (Self::Bool, value @ StdValue::Bool(_))
            | (Self::Char, value @ StdValue::Char(_))
            | (Self::Text, value @ StdValue::Text(_)) => Some(value),
            (Self::Text, StdValue::Collected(items)) => {
                methods::concatenated(&items).map(StdValue::Text)
            }
            (Self::List(_, Some(length)), StdValue::List(items)) if items.len() != *length => None,
            (Self::List(inner, _), StdValue::List(items) | StdValue::Collected(items)) => items
                .into_iter()
                .map(|item| inner.hold(item))
                .collect::<Option<Vec<_>>>()
                .map(StdValue::List),
            (Self::Maybe(inner), StdValue::Maybe(item)) => match item {
                Some(item) => Some(maybe(Some(inner.hold(*item)?))),
                None => Some(maybe(None)),
            },
            _ => None,
        }
    }
}

/// One version of an owner: a plain function of values this module reads.
struct Version {
    parameters: Vec<(String, Shape)>,
    /// The declared return type, when it is one this module reads.
    returned: Option<Shape>,
    body: ast::BlockExpr,
}

impl Version {
    fn read(text: &str) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        if function.async_token().is_some()
            || function.generic_param_list().is_some_and(|generics| {
                generics
                    .generic_params()
                    .any(|parameter| !matches!(parameter, ast::GenericParam::LifetimeParam(_)))
            })
        {
            return None;
        }
        let list = function.param_list()?;
        let body = function.body()?;
        if list.self_param().is_some()
            || has_attribute(list.syntax())
            || has_attribute(body.syntax())
        {
            return None;
        }
        let parameters = list
            .params()
            .map(|parameter| {
                Some((
                    plain_binder(&parameter.pat()?)?,
                    Shape::of(&parameter.ty()?)?,
                ))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            parameters,
            returned: function
                .ret_type()
                .and_then(|returned| Shape::of(&returned.ty()?)),
            body,
        })
    }

    /// Whether the body calls a method or a macro. A change to a plain
    /// comparison or constant belongs to the readings before this one.
    fn calls_std(&self) -> bool {
        self.body.syntax().descendants().any(|node| {
            ast::MethodCallExpr::can_cast(node.kind()) || ast::MacroCall::can_cast(node.kind())
        })
    }

    /// What this version returns at `arguments`, already held to the declared
    /// parameter types. The return type decides what a bare `collect` builds
    /// and how wide a bare integer is.
    fn at(&self, arguments: &[StdValue]) -> Option<StdValue> {
        let names = self
            .parameters
            .iter()
            .map(|(name, _)| name.clone())
            .zip(arguments.iter().cloned())
            .collect();
        let value = block_value(&self.body, &Names::Bound(names), 0)?;
        match &self.returned {
            Some(shape) => shape.hold(value),
            None => Some(value),
        }
    }
}

/// The name an immutable by-value binding gives.
fn plain_binder(pattern: &ast::Pat) -> Option<String> {
    let ast::Pat::IdentPat(pattern) = pattern else {
        return None;
    };
    (pattern.mut_token().is_none() && pattern.ref_token().is_none() && pattern.pat().is_none())
        .then(|| pattern.name())?
        .map(|name| name.text().to_string())
}

/// What a plain name in an evaluated expression means.
enum Names<'a> {
    /// The owner's parameters, its `let` bindings and closure parameters.
    Bound(BTreeMap<String, StdValue>),
    /// A test body, read through the immutable `let` before the owner call at
    /// this offset, or as this row of the literal table the call's loop runs
    /// over.
    Test {
        body: &'a str,
        call: usize,
        row: Option<usize>,
    },
}

impl Names<'_> {
    fn value(&self, name: &str, depth: usize) -> Option<StdValue> {
        match self {
            Self::Bound(names) => names.get(name).cloned(),
            Self::Test { body, call, row } => {
                if let Some(row) = row
                    && let Some(cells) = constant_table_column(body, name)
                {
                    return evaluate(&parse_expression(cells.get(*row)?)?, self, depth + 1);
                }
                if body.contains("#[cfg") || !test_has_one_immutable_let_before(body, name, *call) {
                    return None;
                }
                let initializer = parse_expression(&let_initializer_at(body, name, Some(*call))?)?;
                evaluate(&initializer, self, depth + 1)
            }
        }
    }

    /// These names with the bindings `pattern` takes from `value`. A test's
    /// own closures are not read.
    fn with(&self, pattern: &ast::Pat, value: StdValue) -> Option<Names<'static>> {
        fn bind(
            names: &mut BTreeMap<String, StdValue>,
            pattern: &ast::Pat,
            value: StdValue,
        ) -> Option<()> {
            match (pattern, value) {
                (ast::Pat::WildcardPat(_), _) => Some(()),
                (ast::Pat::RefPat(reference), value) => bind(names, &reference.pat()?, value),
                (ast::Pat::TuplePat(tuple), StdValue::Tuple(values)) => {
                    let fields: Vec<ast::Pat> = tuple.fields().collect();
                    (fields.len() == values.len()).then_some(())?;
                    fields
                        .iter()
                        .zip(values)
                        .try_for_each(|(field, value)| bind(names, field, value))
                }
                (pattern, value) => {
                    names.insert(plain_binder(pattern)?, value);
                    Some(())
                }
            }
        }
        let Self::Bound(names) = self else {
            return None;
        };
        let mut names = names.clone();
        bind(&mut names, pattern, value)?;
        Some(Names::Bound(names))
    }
}

/// Whether anything under `node` carries an attribute. A `#[cfg]` can take an
/// array element or an argument out.
fn has_attribute(node: &SyntaxNode) -> bool {
    node.descendants()
        .any(|node| ast::Attr::can_cast(node.kind()))
}

/// `text` as one expression without attributes, held to the parser's nesting
/// budget.
fn parse_expression(text: &str) -> Option<ast::Expr> {
    let expression =
        parse_clean_source_file_memoized(&format!("fn ripr_operand() {{ let _ = {text}\n; }}"))?
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::LetStmt::cast)?
            .initializer()?;
    (!has_attribute(expression.syntax())).then_some(expression)
}

/// The arguments of every call `test` makes to `owner`, held to the owner's
/// parameter types: empty when the test never names it, `None` when a mention
/// is not a call that is read.
fn owner_calls(
    test: &TestSummary,
    owner: &str,
    parameters: &[(String, Shape)],
) -> Option<Vec<Vec<StdValue>>> {
    let body = test.body.as_str();
    if !body.contains(owner) {
        return Some(Vec::new());
    }
    let masked = mask_comments_and_strings(body);
    let mentions: Vec<usize> = name_offsets(&masked, owner).collect();
    if mentions.is_empty() {
        return Some(Vec::new());
    }
    if test
        .let_bindings
        .iter()
        .any(|binding| binding.name == owner)
        || body_declares_same_name_fn(test, owner)
    {
        return None;
    }
    let mut calls = Vec::new();
    for at in mentions {
        // #20336: `Version::read` refuses an owner with a `self` parameter, so
        // a method or field spelled like the owner (`.max()` in the expected
        // value of a test of `fn max`) belongs to another item and is no call
        // of it.
        if masked
            .get(..at)
            .is_none_or(|before| before.trim_end().ends_with('.'))
        {
            continue;
        }
        let from = at + owner.len();
        let call = parse_expression(body.get(at..from + parenthesized(masked.get(from..)?)?)?)?;
        let ast::Expr::CallExpr(call) = call else {
            return None;
        };
        let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
        (arguments.len() == parameters.len()).then_some(())?;
        // #21476: a call in a loop over literal rows is one call for each row.
        let rows = match table_length(body, &arguments)? {
            0 => vec![None],
            rows => (0..rows).map(Some).collect(),
        };
        for row in rows {
            let names = Names::Test {
                body,
                call: at,
                row,
            };
            calls.push(
                arguments
                    .iter()
                    .zip(parameters)
                    .map(|(argument, (_, shape))| shape.hold(evaluate(argument, &names, 0)?))
                    .collect::<Option<Vec<_>>>()?,
            );
        }
    }
    Some(calls)
}

/// How many rows the literal table has whose columns `arguments` name, 0 when
/// they name none, `None` when their columns differ in length.
fn table_length(body: &str, arguments: &[ast::Expr]) -> Option<usize> {
    let mut lengths = arguments
        .iter()
        .flat_map(|argument| argument.syntax().descendants())
        .filter_map(ast::NameRef::cast)
        .filter_map(|name| constant_table_column(body, name.text()))
        .map(|cells| cells.len());
    let first = lengths.next().unwrap_or(0);
    lengths.all(|length| length == first).then_some(first)
}

/// How much of `text` its leading parenthesized group takes.
fn parenthesized(text: &str) -> Option<usize> {
    if !text.trim_start().starts_with('(') {
        return None;
    }
    let mut depth = 0usize;
    for (at, character) in text.char_indices() {
        match character {
            '(' => depth += 1,
            ')' => {
                depth = depth.checked_sub(1)?;
                if depth == 0 {
                    return Some(at + 1);
                }
            }
            _ => {}
        }
    }
    None
}

/// The value of a block of plain `let` statements and a tail (or one final
/// `return`).
fn block_value(block: &ast::BlockExpr, names: &Names<'_>, depth: usize) -> Option<StdValue> {
    let list = block.stmt_list()?;
    if block.modifier().is_some() || list.items().next().is_some() {
        return None;
    }
    let mut bound: Option<Names<'static>> = None;
    let mut returned = None;
    for statement in list.statements() {
        if returned.is_some() {
            return None;
        }
        let names = bound.as_ref().unwrap_or(names);
        match statement {
            ast::Stmt::LetStmt(binding) => {
                if binding.let_else().is_some() || binding.attrs().next().is_some() {
                    return None;
                }
                let mut value = evaluate(&binding.initializer()?, names, depth + 1)?;
                if let Some(ty) = binding.ty() {
                    value = Shape::of(&ty)?.hold(value)?;
                }
                bound = Some(names.with(&binding.pat()?, value)?);
            }
            ast::Stmt::ExprStmt(statement) => {
                let ast::Expr::ReturnExpr(exit) = statement.expr()? else {
                    return None;
                };
                returned = Some(evaluate(&exit.expr()?, names, depth + 1)?);
            }
            ast::Stmt::Item(_) => return None,
        }
    }
    match (returned, list.tail_expr()) {
        (Some(value), None) => Some(value),
        (None, Some(ast::Expr::ReturnExpr(exit))) if depth == 0 => {
            evaluate(&exit.expr()?, bound.as_ref().unwrap_or(names), depth + 1)
        }
        (None, Some(tail)) => evaluate(&tail, bound.as_ref().unwrap_or(names), depth + 1),
        _ => None,
    }
}

fn evaluate(expr: &ast::Expr, names: &Names<'_>, depth: usize) -> Option<StdValue> {
    if depth > MAX_DEPTH {
        return None;
    }
    let read = |expr: Option<ast::Expr>| evaluate(&expr?, names, depth + 1);
    let all = |items: &mut dyn Iterator<Item = ast::Expr>| {
        items
            .map(|item| read(Some(item)))
            .collect::<Option<Vec<_>>>()
    };
    match expr {
        ast::Expr::ParenExpr(paren) => read(paren.expr()),
        ast::Expr::RefExpr(reference) if reference.mut_token().is_none() => read(reference.expr()),
        ast::Expr::Literal(literal) => literal_value(literal),
        ast::Expr::PathExpr(_) => match path_text(expr)?.as_str() {
            "None" => Some(maybe(None)),
            name => names.value(name, depth),
        },
        ast::Expr::PrefixExpr(prefix) => match (prefix.op_kind()?, read(prefix.expr())?) {
            (ast::UnaryOp::Deref, value) => Some(value),
            (ast::UnaryOp::Not, StdValue::Bool(value)) => Some(StdValue::Bool(!value)),
            (ast::UnaryOp::Neg, StdValue::Int(Integer { value, ty }))
                if ty.is_none_or(|ty| ty.starts_with('i')) =>
            {
                Integer::new(value.checked_neg()?, ty).map(StdValue::Int)
            }
            _ => None,
        },
        ast::Expr::BinExpr(binary) => {
            let ast::BinaryOp::CmpOp(op) = binary.op_kind()? else {
                return None;
            };
            methods::compare(op, &read(binary.lhs())?, &read(binary.rhs())?).map(StdValue::Bool)
        }
        ast::Expr::BlockExpr(block) => block_value(block, names, depth + 1),
        ast::Expr::FieldExpr(field) => {
            let StdValue::Tuple(values) = read(field.expr())? else {
                return None;
            };
            let at: usize = field.name_ref()?.text().parse().ok()?;
            values.get(at).cloned()
        }
        ast::Expr::TupleExpr(tuple) => all(&mut tuple.fields()).map(StdValue::Tuple),
        ast::Expr::ArrayExpr(array) => array_value(array, names, depth),
        ast::Expr::MacroExpr(call) => {
            let call = call.macro_call()?;
            let tokens = call.token_tree()?.syntax().text().to_string();
            let inner = tokens.get(1..tokens.len().checked_sub(1)?)?;
            let ast::Expr::ArrayExpr(items) = parse_expression(&format!("[{inner}\n]"))? else {
                return None;
            };
            match call.path()?.syntax().text().to_string().as_str() {
                "vec" | "std::vec" => array_value(&items, names, depth),
                "format" | "std::format" => format_spec::formatted(&items, names, depth),
                _ => None,
            }
        }
        ast::Expr::CallExpr(call) => {
            let callee = path_text(&call.expr()?)?;
            let arguments = all(&mut call.arg_list()?.args())?;
            methods::standard_call(&callee, arguments)
        }
        ast::Expr::MethodCallExpr(call) => {
            let name = call.name_ref()?.text().to_string();
            let receiver = read(call.receiver())?;
            let arguments: Vec<ast::Expr> = call.arg_list()?.args().collect();
            if let Some(generics) = call.generic_arg_list() {
                return arguments
                    .is_empty()
                    .then(|| methods::with_type_argument(&name, receiver, &generics))?;
            }
            if let [callable] = arguments.as_slice()
                && matches!(callable, ast::Expr::ClosureExpr(_) | ast::Expr::PathExpr(_))
                && methods::takes_function(&name, &receiver)
            {
                return methods::with_function(&name, receiver, |argument| {
                    apply(callable, argument, names, depth)
                });
            }
            methods::method_value(&name, receiver, all(&mut arguments.into_iter())?)
        }
        _ => None,
    }
}

/// `callable`, a closure of one parameter or the path of a std conversion, at
/// `argument`.
fn apply(
    callable: &ast::Expr,
    argument: StdValue,
    names: &Names<'_>,
    depth: usize,
) -> Option<StdValue> {
    match callable {
        ast::Expr::ClosureExpr(closure) => {
            if closure.async_token().is_some() || closure.ret_type().is_some() {
                return None;
            }
            let mut parameters = closure.param_list()?.params();
            let (Some(parameter), None) = (parameters.next(), parameters.next()) else {
                return None;
            };
            let argument = match parameter.ty() {
                Some(ty) => Shape::of(&ty)?.hold(argument)?,
                None => argument,
            };
            let names = names.with(&parameter.pat()?, argument)?;
            evaluate(&closure.body()?, &names, depth + 1)
        }
        ast::Expr::PathExpr(_) => match path_text(callable)?.as_str() {
            "str::trim" => methods::method_value("trim", argument, Vec::new()),
            "str::len" | "String::len" => methods::method_value("len", argument, Vec::new()),
            "ToString::to_string" | "str::to_string" | "String::to_string" => {
                methods::method_value("to_string", argument, Vec::new())
            }
            "str::to_owned" | "ToOwned::to_owned" => {
                methods::method_value("to_owned", argument, Vec::new())
            }
            callee => methods::standard_call(callee, vec![argument]),
        },
        _ => None,
    }
}

/// A path as written, without generic arguments or whitespace.
fn path_text(expr: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = expr else {
        return None;
    };
    let text = path.path()?.syntax().text().to_string();
    text.bytes()
        .all(|byte| super::is_ident_byte(byte) || byte == b':')
        .then_some(text)
}

fn array_value(array: &ast::ArrayExpr, names: &Names<'_>, depth: usize) -> Option<StdValue> {
    match array.kind() {
        ast::ArrayExprKind::ElementList(items) => items
            .map(|item| evaluate(&item, names, depth + 1))
            .collect::<Option<Vec<_>>>()
            .map(StdValue::List),
        ast::ArrayExprKind::Repeat {
            initializer,
            repeat,
        } => {
            let item = evaluate(&initializer?, names, depth + 1)?;
            let count = methods::count(&evaluate(&repeat?, names, depth + 1)?)?;
            (count <= MAX_LENGTH).then(|| StdValue::List(vec![item; count]))
        }
    }
}

fn literal_value(literal: &ast::Literal) -> Option<StdValue> {
    match literal.kind() {
        ast::LiteralKind::Bool(value) => Some(StdValue::Bool(value)),
        ast::LiteralKind::Char(value) => Some(StdValue::Char(value.value().ok()?)),
        ast::LiteralKind::String(text) => Some(StdValue::Text(text.value().ok()?.into_owned())),
        ast::LiteralKind::IntNumber(number) => {
            let ty = match number.suffix() {
                None => None,
                Some(suffix) => Some(*INTEGER_TYPES.iter().find(|known| **known == suffix)?),
            };
            Integer::new(i128::try_from(number.value().ok()?).ok()?, ty).map(StdValue::Int)
        }
        _ => None,
    }
}

/// Whether some sample input makes the two versions return different values.
/// The samples come from the parameter types and the literals of both texts:
/// texts and lists around each spelled length, and texts that hold each
/// spelled character or string.
fn some_input_separates(changed: &Version, unchanged: &Version, texts: &[&str]) -> bool {
    some_sample(&changed.parameters, texts, |arguments| {
        matches!(
            (changed.at(arguments), unchanged.at(arguments)),
            (Some(changed), Some(unchanged)) if changed.stays_apart_from(&unchanged)
        )
    })
}

/// Whether `separates` holds at some sample input.
fn some_sample(
    parameters: &[(String, Shape)],
    texts: &[&str],
    separates: impl Fn(&[StdValue]) -> bool,
) -> bool {
    let literals = Literals::read(texts);
    let samples: Vec<Vec<StdValue>> = parameters
        .iter()
        .map(|(_, shape)| literals.samples(shape))
        .collect();
    if samples.is_empty() || samples.iter().any(Vec::is_empty) {
        return false;
    }
    let total = samples
        .iter()
        .try_fold(1usize, |total, values| total.checked_mul(values.len()))
        .unwrap_or(usize::MAX);
    (0..total.min(MAX_SAMPLES)).any(|mut position| {
        let arguments: Vec<StdValue> = samples
            .iter()
            .filter_map(|values| {
                let value = values.get(position % values.len()).cloned();
                position /= values.len();
                value
            })
            .collect();
        separates(&arguments)
    })
}

/// The integers and texts both versions spell.
struct Literals {
    integers: BTreeSet<i128>,
    texts: BTreeSet<String>,
}

impl Literals {
    fn read(sources: &[&str]) -> Self {
        let mut literals = Self {
            integers: BTreeSet::new(),
            texts: BTreeSet::new(),
        };
        for source in sources {
            let Some(parse) = parse_clean_source_file_memoized(source) else {
                continue;
            };
            let tree = parse.tree();
            for token in tree
                .syntax()
                .descendants_with_tokens()
                .filter_map(|element| element.into_token())
            {
                if let Some(number) = ast::IntNumber::cast(token.clone()) {
                    literals.integers.extend(
                        number
                            .value()
                            .ok()
                            .and_then(|value| i128::try_from(value).ok()),
                    );
                } else if let Some(text) = ast::String::cast(token.clone()) {
                    // Digits inside a format string are widths and precisions.
                    literals.integers.extend(
                        text.text()
                            .split(|character: char| !character.is_ascii_digit())
                            .filter_map(|digits| digits.parse::<i128>().ok()),
                    );
                    literals
                        .texts
                        .extend(text.value().ok().map(|text| text.into_owned()));
                } else if let Some(character) = ast::Char::cast(token) {
                    literals
                        .texts
                        .extend(character.value().ok().map(String::from));
                }
            }
        }
        literals
    }

    /// Each spelled integer and its neighbours.
    fn around_integers(&self) -> impl Iterator<Item = i128> {
        self.integers
            .iter()
            .flat_map(|at| [at.checked_sub(1), Some(*at), at.checked_add(1)])
            .flatten()
    }

    fn samples(&self, shape: &Shape) -> Vec<StdValue> {
        let lengths = || {
            [0, 1, 2, 3]
                .into_iter()
                .chain(self.around_integers())
                .filter_map(|length| usize::try_from(length).ok())
                .filter(|length| *length <= MAX_LENGTH)
                .collect::<BTreeSet<_>>()
        };
        match shape {
            Shape::Int(ty) => [0, 1, -1, 2, 3, 5, 7, 10, 60, 100, 255, 1000, 65536]
                .into_iter()
                .chain(self.around_integers())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .filter_map(|value| Integer::new(value, Some(ty)).map(StdValue::Int))
                .collect(),
            Shape::Bool => vec![StdValue::Bool(true), StdValue::Bool(false)],
            Shape::Char => "aA1 "
                .chars()
                .chain(self.texts.iter().filter_map(|text| text.chars().next()))
                .map(StdValue::Char)
                .collect(),
            Shape::Text => {
                let spelled = self.texts.iter().flat_map(|text| {
                    [
                        text.clone(),
                        format!("{text}a"),
                        format!("a{text}"),
                        format!("a{text}b{text}c{text}d"),
                    ]
                });
                let sized = lengths()
                    .into_iter()
                    .map(|length| ('a'..='z').cycle().take(length).collect::<String>());
                spelled.chain(sized).map(StdValue::Text).collect()
            }
            Shape::List(item, length) => {
                let items: Vec<StdValue> = match &**item {
                    Shape::Int(ty) => (1..)
                        .take(MAX_LENGTH)
                        .map_while(|value| Integer::new(value, Some(ty)).map(StdValue::Int))
                        .collect(),
                    Shape::Text => (0..MAX_LENGTH)
                        .map(|at| StdValue::Text(format!("a{at}")))
                        .collect(),
                    item => self.samples(item),
                };
                let cycled = |length: usize| items.iter().cycle().take(length).cloned().collect();
                if let Some(length) = length {
                    return (*length <= MAX_LENGTH)
                        .then(|| StdValue::List(cycled(*length)))
                        .into_iter()
                        .collect();
                }
                let mut lists: Vec<StdValue> = lengths()
                    .into_iter()
                    .map(|length| StdValue::List(cycled(length)))
                    .collect();
                lists.push(StdValue::List(self.samples(item)));
                lists
            }
            Shape::Maybe(item) => std::iter::once(maybe(None))
                .chain(
                    self.samples(item)
                        .into_iter()
                        .map(|value| maybe(Some(value))),
                )
                .collect(),
            Shape::Inferred => Vec::new(),
        }
    }
}

/// Whether a file gives another meaning to something the evaluation reads by
/// its spelling in `body`: a std type, constructor or macro declared in the
/// file or imported from outside std, a `#[macro_use]` that may bring such a
/// macro in, or a trait of the file that declares a method `body` calls. A file that does not parse cannot show that it
/// does not.
fn rebinds_a_read_name(source: &str, body: &str) -> bool {
    const READ_NAMES: [&str; 13] = [
        "bool", "char", "str", "String", "Vec", "Option", "Some", "None", "Ok", "Err", "format",
        "vec", "ToString",
    ];
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return true;
    };
    let read = |name: &str| READ_NAMES.contains(&name);
    source.contains("no_implicit_prelude")
        || source.contains("macro_use")
        || parse.tree().syntax().descendants().any(|node| {
            if let Some(leaf) = ast::UseTree::cast(node.clone()) {
                if let Some(rename) = leaf.rename() {
                    return rename.name().is_some_and(|name| read(name.text()));
                }
                let imports_a_read_name = leaf.use_tree_list().is_none()
                    && leaf
                        .path()
                        .and_then(|path| path.segment()?.name_ref())
                        .is_some_and(|name| read(name.text()));
                return imports_a_read_name && !imported_from_std(&leaf);
            }
            let Some(name) = ast::Name::cast(node) else {
                return false;
            };
            let Some(declared) = name.syntax().parent() else {
                return false;
            };
            if ast::IdentPat::can_cast(declared.kind())
                || ast::RecordField::can_cast(declared.kind())
                || ast::Rename::can_cast(declared.kind())
            {
                return false;
            }
            if ast::Fn::can_cast(declared.kind()) {
                return declared
                    .ancestors()
                    .any(|item| ast::Trait::can_cast(item.kind()))
                    && super::count_name_tokens(body, name.text()) > 0;
            }
            read(name.text())
        })
}

/// Whether the outermost path of the import `leaf` belongs to starts at std.
fn imported_from_std(leaf: &ast::UseTree) -> bool {
    leaf.syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .last()
        .and_then(|root| root.path())
        .is_some_and(|path| {
            let text = path.syntax().text().to_string();
            let root = text.trim_start_matches("::").split("::").next();
            matches!(root, Some("std" | "core" | "alloc"))
        })
}

#[cfg(test)]
mod tests;
