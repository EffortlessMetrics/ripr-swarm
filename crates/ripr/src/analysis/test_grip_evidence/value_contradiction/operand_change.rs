//! #20202: read a compared operand on both versions of the changed owner.
//!
//! `assert_eq!(checkout(100).min(1), 1)` passes on both versions of
//! `discount` when `checkout` only returns `discount`'s result: the `min(1)`
//! maps 100 and 90 to the same 1. The text fold behind
//! [`super::asserted_operand_collapses_change`] rebuilds the operand as one
//! function of the owner's declared integer type, so it reads neither a call
//! of a wrapper nor an operand that leaves that type (`(owner(100) as
//! i32).signum()`, `owner(100).to_string().len().min(1)`).
//!
//! This module evaluates the operand's syntax tree instead, once per version,
//! with every integer held to its own type. The call it starts from is one
//! call of the owner or of a function that forwards the owner's result, by its
//! name or by a path (#20208).
//! When some expression around that call has one value on both versions while
//! the call itself has two, nothing outside that expression can tell the
//! versions apart. A call whose value is not evaluated still counts as two
//! different values, so an expression that drops it (`(owner(n), 7).1`) is read
//! the same way. Anything else unread (an unknown function, a value the test
//! does not spell, a possible overflow) leaves the assertion's reading alone.

use super::owner_fold::{Folded, OwnerFold};
use super::{
    Value, count_name_tokens, declared_integer_range, invisibility_operands, let_initializer_at,
    plain_name, single_occurrence, strip_parens, wrap_to_width,
};
use crate::analysis::extract::mask_comments_and_strings;
use crate::analysis::facts::{FunctionSummary, TestFact as TestSummary};
use crate::analysis::rust_index::RustIndex;
use crate::analysis::syntax::{parse_clean_source_file_memoized, rust_nesting_refusal};
use crate::analysis::value_resolution::test_has_one_immutable_let_before;
use ra_ap_syntax::ast::RangeItem;
use ra_ap_syntax::{
    AstNode, ast,
    ast::{ArithOp, BinaryOp, CmpOp, HasArgList, HasGenericArgs, HasName, LogicOp, Ordering},
};
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

mod agreement;
mod body_owner;
mod cases;
mod closures;
mod constants;
mod containers;
mod durations;
mod early_exits;
mod file_functions;
mod float;
mod formatting;
mod linked_items;
mod locks;
mod part_read;
mod patterns;
mod receiver;
mod reordering;
mod std_values;
mod types;
mod written;

pub(in crate::analysis) use agreement::{
    RelatedTests, a_test_may_tell_apart, tests_agree_on_the_change,
};
use body_owner::{BodyOwner, Declared};
pub(in crate::analysis) use cases::TestCases;
use constants::Constants;
use containers::Entries;
use early_exits::Exits;
use file_functions::{Calls, FileFunctions};
use float::Float;
pub(in crate::analysis) use linked_items::CrateFiles;
pub(in crate::analysis) use locks::assigns_through_a_lock;
use patterns::{Bound, with};
use receiver::Receiver;
use types::Types;

/// How many elements `[1; 30]` may hold to be read.
const MAX_REPEATED: usize = 1_000;
/// Local bindings and wrapper calls nested deeper than this are not read.
const MAX_DEPTH: usize = 8;

/// What the caller knows about the files the evaluated text comes from.
#[derive(Clone, Copy)]
pub(in crate::analysis) struct OperandFiles<'a> {
    /// Whether the test's file declares this helper and its body never reads
    /// the argument.
    pub(in crate::analysis) helper_ignores_argument: &'a dyn Fn(&str) -> bool,
    /// Whether one of the files gives another meaning to a name this module
    /// reads by its spelling ([`rebinds_a_read_name`], whose second argument
    /// this one is). Asked only when the operand would otherwise hide the
    /// change.
    pub(in crate::analysis) rebind_a_read_name: &'a dyn Fn(bool) -> bool,
    /// Whether [`tests_agree_on_the_change`] holds, so an assertion whose every
    /// operand is one value on both versions observes none of the change
    /// (#20831).
    pub(in crate::analysis) returned_value_change: bool,
    /// The owner's whole text before the diff. A changed text the body spells
    /// more than once (`return "0sec"` beside a tail `"0sec"`) does not say
    /// which one the diff wrote.
    pub(in crate::analysis) old_owner: Option<&'a str>,
    /// The owner's file, which declares the type a changed method reads as
    /// `self` (#20969).
    pub(in crate::analysis) owner_source: Option<&'a str>,
    /// The lines the diff adds or removes in the owner's file. `None` when the
    /// diff is not at hand, and no constant of the file is read then (#21014).
    pub(in crate::analysis) owner_file_changed_lines: Option<&'a [usize]>,
    /// The files of the workspace, for the constants that stand beside a test
    /// (#23389).
    pub(in crate::analysis) index: Option<&'a RustIndex>,
}

impl OperandFiles<'_> {
    /// The structs and enums of the owner's file.
    fn types(&self) -> Rc<Types> {
        self.owner_source.map_or_else(Rc::default, |source| {
            Types::of(source, self.owner_file_changed_lines)
        })
    }
}

/// Whether the one compared operand of `oracle_text` that calls `owner` or one
/// of `forwarders` hides the change: some expression around that call has the
/// same value on both versions, so the assertion passes on both or fails on
/// both.
///
/// Each forwarder's body calls the function before it (the first one calls
/// `owner`); the caller establishes that these names resolve to those
/// functions. `change` is the baseline and the current text of the changed
/// expression. `false` when the operand keeps the versions apart, when it is
/// not read, when several operands or several calls are involved, and when the
/// call itself has one integer or `bool` value on both versions (its input
/// reaches no difference, which is another reading's to say) unless the change
/// is to a returned value and every compared operand is read. No other reading
/// evaluates a returned string, list, `Option` or `Result`, so one such value
/// is `true` here where the changed condition answers differently at the
/// call's arguments (#22524). Where it answers the same, the input is far from
/// the change, and the finding should name the input that is missing.
pub(in crate::analysis) fn asserted_operand_hides_change(
    owner: &FunctionSummary,
    forwarders: &[&FunctionSummary],
    change: Option<(&str, &str)>,
    test: &TestSummary,
    oracle_text: &str,
    files: OperandFiles<'_>,
) -> bool {
    let Some(mut reading) = Reading::of(owner, forwarders, test, oracle_text, files) else {
        return false;
    };
    // A bare local stays a name here, so its binding is read by the rule
    // every other local follows.
    // The condition of a bare `assert!` is asked about only when no test tells
    // the versions apart: alone, `assert!(f(100) > 0)` is weak for its own
    // reason, which its next step names.
    let operands = if files.returned_value_change {
        compared_operands(oracle_text, reading.test_body)
    } else {
        invisibility_operands(oracle_text, reading.test_body)
    };
    let current = owner.body.as_str();
    let baseline = baseline_text(current, change, files.old_owner);
    if files.returned_value_change
        && let Some(baseline) = &baseline
    {
        reading.constants = Rc::new(Constants::read(owner, baseline, test, files));
        reading.receiver = Receiver::of(owner, files);
        reading.body_owner = versions(files, reading.receiver.as_deref(), current, baseline);
        if reading.leaves_one_value(&operands) == Some(true) {
            return !(files.rebind_a_read_name)(true);
        }
        reading.receiver = None;
        reading.body_owner = None;
    }
    let mut holding = operands
        .iter()
        .map(|operand| operand.binding.as_deref().unwrap_or(&operand.text))
        .filter(|operand| reading.may_hold_call(operand, 0));
    let (Some(operand), None) = (holding.next(), holding.next()) else {
        return false;
    };
    if let Some(baseline) = &baseline {
        reading.owner = OwnerVersions::read(current, baseline);
        reading.receiver = Receiver::of(owner, files);
        if reading.owner.is_none() {
            reading.body_owner = versions(files, reading.receiver.as_deref(), current, baseline);
        }
    }
    // The changed expression on each version, when both parse alone.
    reading.edit =
        change.and_then(|(before, after)| parse_operand(before).zip(parse_operand(after)));
    let collapses = |reading: &Reading<'_>| {
        parse_operand(operand).and_then(|operand| reading.collapses(&operand, 0))
    };
    let mut hides = collapses(&reading);
    // #22965: the integer fold reads no loop, no `match` and no `if let`, so an
    // owner that returns a number from inside one is run as a body. A plain
    // `if n == 0 { return .. }` is the infection stage's to read, which then
    // names the input that is missing.
    if hides.is_none() && reading.owner.is_some() && early_exits::returns_from_inside(current) {
        reading.owner = None;
        reading.body_owner = baseline
            .as_deref()
            .and_then(|baseline| versions(files, reading.receiver.as_deref(), current, baseline));
        hides = collapses(&reading);
    }
    let mut hides = hides == Some(true);
    if !hides && files.returned_value_change {
        // #20831: `assert_eq!(f(3), "0sec")` beside a changed `return "0sec"`
        // that only `f(0)` takes: the call and the expected text are the same
        // on both versions, so the shared text is no evidence of the changed
        // exit. #20956: the integer fold reads no `match` and no float, so an
        // owner it holds is run as a body too.
        reading.owner = None;
        reading.body_owner = baseline
            .and_then(|baseline| versions(files, reading.receiver.as_deref(), current, &baseline));
        hides = reading.body_owner.is_some() && reading.agree(&operands) == Some(true);
    }
    hides && !(files.rebind_a_read_name)(reading.body_owner.is_some())
}

/// The owner's two texts as bodies to run, with the type's name in place of
/// `Self` in a method or an associated function.
fn versions(
    files: OperandFiles<'_>,
    receiver: Option<&Receiver>,
    current: &str,
    baseline: &str,
) -> Option<Rc<BodyOwner>> {
    let types = files.types();
    match receiver {
        Some(of) => BodyOwner::read(&of.spell_out(current), &of.spell_out(baseline), &types),
        None => BodyOwner::read(current, baseline, &types),
    }
    .map(Rc::new)
}

/// The owner's text before the change: `current` with the one place that
/// spells the changed text put back, or `old_owner` when there are several.
fn baseline_text(
    current: &str,
    change: Option<(&str, &str)>,
    old_owner: Option<&str>,
) -> Option<String> {
    let (before, after) = change.filter(|(before, after)| before != after)?;
    match current.matches(after).count() {
        1 => Some(current.replacen(after, before, 1)),
        _ => old_owner.map(str::to_string),
    }
}

/// Whether `test` compares a value that holds the call of `owner` with these
/// arguments (a call behind a path only where the `bool` allows it), reads it whole on both versions, and finds two values:
/// `assert_eq!(f(1, 50).1, 2)` where `f` returns `(4, 1)` and `(4, 2)`.
/// `false` when any part of the operand or of the owner is not evaluated, so
/// `f(1, 50).0` and `fee(n)` show nothing. `rebind_a_read_name` is the one of
/// [`OperandFiles`].
pub(super) fn an_asserted_operand_shows_change(
    owner: &FunctionSummary,
    baseline: &str,
    test: &TestSummary,
    call: (&[String], bool),
    rebind_a_read_name: &dyn Fn(bool) -> bool,
) -> bool {
    let current = owner.body.as_str();
    let types = Rc::<Types>::default();
    let versions = OwnerVersions::read(current, baseline);
    let body_owner = match versions {
        Some(_) => None,
        None => BodyOwner::read(current, baseline, &types).map(Rc::new),
    };
    if versions.is_none() && body_owner.is_none() || rebind_a_read_name(body_owner.is_some()) {
        return false;
    }
    let mut reading = Reading {
        names: vec![owner.name.as_str()],
        wrappers: Vec::new(),
        owner: versions,
        body_owner,
        receiver: None,
        edit: None,
        test_body: test.body.as_str(),
        assertion: "",
        initializers: RefCell::default(),
        helper_ignores_argument: &|_| false,
        constants: Rc::default(),
        types,
        calls: Calls::of(None, Some(test.body.as_str().to_string())),
        exits: Exits::default(),
    };
    test.assertions.iter().any(|assertion| {
        reading.assertion = assertion.text.trim();
        reading.initializers = RefCell::default();
        let operands = deciding_operands(reading.assertion);
        let mut holding = operands
            .iter()
            .filter(|operand| reading.may_hold_call(operand, 0));
        let (Some(operand), None) = (holding.next(), holding.next()) else {
            return false;
        };
        parse_operand(operand).is_some_and(|operand| {
            reading.holds_call_with(&operand, call, 0)
                && reading.on_both(&operand).is_some_and(|(new, old)| {
                    new.is_evaluated() && old.is_evaluated() && !new.same(&old)
                })
        })
    })
}

/// The operands of an assertion that one value of each decides: the sides of
/// an equality, or a condition. `assert_ne!(f(1, 50), 7)` may hold for two
/// different values.
fn deciding_operands(assertion: &str) -> Vec<String> {
    if let Some((asserts_inequality, sides)) = super::equality_assertion_shape(assertion) {
        return if asserts_inequality {
            Vec::new()
        } else {
            sides.into_iter().take(2).collect()
        };
    }
    if let Some(sides) = crate::analysis::classify::equality_condition_operands(assertion) {
        return Vec::from(sides);
    }
    super::boolean_assertion_call(assertion)
        .map(|(condition, _)| vec![condition])
        .unwrap_or_default()
}

/// Whether `source` declares or imports something under a name the evaluation
/// reads by its spelling: a primitive type (`type u8 = u16;`), `Some`, `std`
/// or `core` (`mod std { .. }`), or a trait's own `to_string` or `clone`. A
/// file that does not parse cannot show that it does not. With
/// `returned_values`, the names a returned string, vector, `Option` or
/// `Result` is spelled with count too.
pub(in crate::analysis) fn rebinds_a_read_name(source: &str, returned_values: bool) -> bool {
    let Some(parse) = parse_clean_source_file_memoized(source) else {
        return true;
    };
    let read = |name: &str| {
        matches!(name, "bool" | "Some" | "std" | "core") || INTEGER_TYPES.contains(&name)
    };
    let read_in_value = |name: &str| {
        returned_values
            && matches!(
                name,
                "None"
                    | "Ok"
                    | "Err"
                    | "String"
                    | "Vec"
                    | "vec"
                    | "format"
                    | "f32"
                    | "f64"
                    | "Box"
                    | "Rc"
                    | "Arc"
                    | "matches"
                    | "assert"
                    | "assert_eq"
                    | "assert_ne"
            )
    };
    parse.tree().syntax().descendants().any(|node| {
        if let Some(leaf) = ast::UseTree::cast(node.clone()) {
            return leaf.use_tree_list().is_none()
                && leaf.rename().is_none()
                && leaf
                    .path()
                    .filter(|path| path.qualifier().is_some())
                    .and_then(|path| path.segment()?.name_ref())
                    .is_some_and(|name| {
                        read(name.text()) || read_in_value(name.text()) && !names_std(&leaf)
                    });
        }
        let Some(name) = ast::Name::cast(node) else {
            return false;
        };
        let Some(declared) = name.syntax().parent() else {
            return false;
        };
        let name = name.text();
        // A field, or a local such as `let std = deviation(..)`, is not what
        // a type, a path or a call names. `type Err = String;` in an `impl` is
        // named `Self::Err` only (#21900).
        if ast::TypeAlias::can_cast(declared.kind())
            && declared
                .parent()
                .is_some_and(|around| ast::AssocItemList::can_cast(around.kind()))
        {
            return false;
        }
        if ast::IdentPat::can_cast(declared.kind()) || ast::RecordField::can_cast(declared.kind()) {
            return false;
        }
        if ast::Variant::can_cast(declared.kind()) {
            return name == "Some" || read_in_value(name);
        }
        if ast::Fn::can_cast(declared.kind()) {
            return name == "Some"
                || returned_values
                    && std_values::found_through_a_reference(name)
                    && std_values::of_a_type_of_std(&declared)
                || (matches!(name, "to_string" | "clone")
                    || returned_values && name == "to_owned")
                    && declared
                        .ancestors()
                        .any(|item| ast::Trait::can_cast(item.kind()));
        }
        read(name) || read_in_value(name)
    })
}

/// Whether this import's path starts at the standard library.
fn names_std(leaf: &ast::UseTree) -> bool {
    leaf.syntax()
        .ancestors()
        .filter_map(ast::UseTree::cast)
        .last()
        .and_then(|root| root.path()?.first_segment()?.name_ref())
        .is_some_and(|name| matches!(name.text(), "std" | "core" | "alloc"))
}

/// Which version of the owner an evaluation runs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Version {
    Current,
    Baseline,
}

/// The owner on each version, with the scalar type both return.
struct OwnerVersions {
    current: OwnerFold,
    baseline: OwnerFold,
    returned: Scalar,
}

impl OwnerVersions {
    fn read(current: &str, baseline: &str) -> Option<Self> {
        let returned = declared_return(current)?;
        let (current, baseline) = OwnerFold::read(current).zip(OwnerFold::read(baseline))?;
        let plain = |fold: &OwnerFold| !fold.has_receiver() && !fold.has_record_parameters();
        (plain(&current) && plain(&baseline)).then_some(Self {
            current,
            baseline,
            returned,
        })
    }

    fn at(&self, version: Version, arguments: &[i128]) -> Option<Operand> {
        let fold = match version {
            Version::Current => &self.current,
            Version::Baseline => &self.baseline,
        };
        match (fold.at(None, arguments)?, self.returned) {
            (Folded::Scalar(Value::Int(value)), Scalar::Int(ty)) => integer(value, Some(ty)),
            (Folded::Scalar(Value::Bool(value)), Scalar::Bool) => Some(Operand::Bool(value)),
            _ => None,
        }
    }
}

/// A function whose whole body is one expression over its parameters.
struct Wrapper {
    parameters: Vec<(String, Declared)>,
    tail: ast::Expr,
}

impl Wrapper {
    fn read(function: &FunctionSummary, types: &Types) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(function.body.as_str())?;
        let item = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        let list = item.param_list()?;
        if list.self_param().is_some() {
            return None;
        }
        let parameters = list
            .params()
            .map(|param| {
                let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
                    return None;
                };
                if pattern.ref_token().is_some() || pattern.pat().is_some() {
                    return None;
                }
                let declared = Declared::read(&param.ty()?, &|name| types.named(name));
                declared
                    .is_typed()
                    .then_some((pattern.name()?.text().to_string(), declared))
            })
            .collect::<Option<Vec<_>>>()?;
        Some(Self {
            parameters,
            tail: block_tail(&item.body()?)?,
        })
    }
}

/// A primitive type the evaluation holds values to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Scalar {
    Int(&'static str),
    Bool,
}

impl Scalar {
    fn named(text: &str) -> Option<Self> {
        let text = text.trim();
        if text == "bool" {
            return Some(Self::Bool);
        }
        INTEGER_TYPES
            .iter()
            .find(|name| **name == text)
            .map(|name| Self::Int(name))
    }
}

/// The integer types evaluated here.
const INTEGER_TYPES: &[&str] = &[
    "u8", "u16", "u32", "u64", "u128", "usize", "i8", "i16", "i32", "i64", "i128", "isize",
];

/// The values of `ty` this module reads. A pointer-sized type is read only
/// where a 32-bit and a 64-bit target agree. A 128-bit one is read as far as an
/// `i128` goes, and has no value here beyond (#21946).
fn readable_range(ty: &str) -> Option<(i128, i128)> {
    match ty {
        "usize" => declared_integer_range("u32"),
        "isize" => declared_integer_range("i32"),
        "u128" => Some((0, i128::MAX)),
        "i128" => Some((i128::MIN, i128::MAX)),
        _ => declared_integer_range(ty),
    }
}

/// The exact range of `ty`, which wrapping and saturating results depend on.
fn exact_range(ty: Option<&'static str>) -> Option<(i128, i128)> {
    declared_integer_range(ty?)
}

/// One evaluated expression.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Operand {
    /// `ty` is `None` while only unsuffixed literals are involved.
    Int {
        value: i128,
        ty: Option<&'static str>,
    },
    Bool(bool),
    Float(Float),
    Text(String),
    Maybe(Option<Box<Operand>>),
    /// `None`, with the default of the payload type its function declares.
    Empty(Box<Operand>),
    Outcome(Result<Box<Operand>, Box<Operand>>),
    /// A tuple or an array.
    List(Vec<Operand>),
    /// A vector, or an iterator over one.
    Vector(Vec<Operand>),
    /// A struct literal or a tuple struct: the path that names it and each
    /// field it spells, a tuple struct's by position.
    Record(String, BTreeMap<String, Operand>),
    /// A set or a map.
    Keyed(Entries),
    /// A constant or a unit variant, by the path that names it.
    Path(String),
    /// The result of a helper that never reads its argument.
    Constant(String),
    /// What the call returns on one version, where its value is not evaluated.
    Unread(Version),
}

impl Operand {
    /// Whether no part of the value is one a call left unread.
    fn is_read(&self) -> bool {
        match self {
            Self::Unread(_) => false,
            Self::Maybe(Some(held)) | Self::Outcome(Ok(held) | Err(held)) => held.is_read(),
            Self::List(held) | Self::Vector(held) => held.iter().all(Self::is_read),
            Self::Record(_, fields) => fields.values().all(Self::is_read),
            Self::Keyed(entries) => entries.operands().all(Self::is_read),
            _ => true,
        }
    }

    /// Whether some number in the value may be rounded another way elsewhere.
    fn is_rough(&self) -> bool {
        match self {
            Self::Float(value) => value.is_rough(),
            Self::Maybe(Some(held)) | Self::Outcome(Ok(held) | Err(held)) => held.is_rough(),
            Self::List(held) | Self::Vector(held) => held.iter().any(Self::is_rough),
            Self::Record(_, fields) => fields.values().any(Self::is_rough),
            Self::Keyed(entries) => entries.operands().any(Self::is_rough),
            _ => false,
        }
    }

    /// Whether every part of the value was computed.
    fn is_evaluated(&self) -> bool {
        match self {
            Self::Int { .. } | Self::Bool(_) | Self::Text(_) | Self::Empty(_) => true,
            Self::Maybe(value) => value.as_ref().is_none_or(|value| value.is_evaluated()),
            Self::Outcome(Ok(value) | Err(value)) => value.is_evaluated(),
            Self::List(values) | Self::Vector(values) => values.iter().all(Self::is_evaluated),
            // Two constants may hold one value.
            Self::Path(_) | Self::Constant(_) | Self::Unread(_) => false,
            // A type of the crate may compare by hand, and floats round.
            Self::Record(..) | Self::Keyed(_) | Self::Float(_) => false,
        }
    }

    /// Whether the two name different unit variants of one enum. A constant
    /// in capitals may hold any value.
    fn is_another_variant(&self, other: &Self) -> bool {
        let (Self::Path(left), Self::Path(right)) = (self, other) else {
            return false;
        };
        let variant = |name: &str| name.contains(|ch: char| ch.is_ascii_lowercase());
        (left.rsplit_once("::").zip(right.rsplit_once("::"))).is_some_and(|(left, right)| {
            left.0 == right.0 && left.1 != right.1 && variant(left.1) && variant(right.1)
        })
    }

    /// Whether two results of one expression are the same value. An
    /// unsuffixed literal takes the type of the value it stands beside
    /// (`Some(5).unwrap_or(5)`), so an unknown type agrees with a known one.
    fn same(&self, other: &Self) -> bool {
        let pairwise = |left: &[Self], right: &[Self]| {
            left.len() == right.len()
                && left.iter().zip(right).all(|(left, right)| left.same(right))
        };
        match (self, other) {
            (
                Self::Int { value, ty },
                Self::Int {
                    value: right,
                    ty: other,
                },
            ) => value == right && shared_type(*ty, *other).is_some(),
            (Self::Float(left), Self::Float(right)) => left.same(*right),
            (Self::Maybe(Some(left)), Self::Maybe(Some(right)))
            | (Self::Outcome(Ok(left)), Self::Outcome(Ok(right)))
            | (Self::Outcome(Err(left)), Self::Outcome(Err(right))) => left.same(right),
            (Self::Empty(_) | Self::Maybe(None), Self::Empty(_) | Self::Maybe(None)) => true,
            (Self::List(left), Self::List(right)) | (Self::Vector(left), Self::Vector(right)) => {
                pairwise(left, right)
            }
            (Self::Keyed(left), Self::Keyed(right)) => left.same(right),
            (Self::Record(left_name, left), Self::Record(right_name, right)) => {
                left_name == right_name
                    && left.len() == right.len()
                    && left
                        .iter()
                        .zip(right)
                        .all(|((left_field, left), (right_field, right))| {
                            left_field == right_field && left.same(right)
                        })
            }
            _ => self == other,
        }
    }
}

/// `value` as an integer of `ty`, when the type holds it.
fn integer(value: i128, ty: Option<&'static str>) -> Option<Operand> {
    if let Some(ty) = ty {
        let (low, high) = readable_range(ty)?;
        if !(low..=high).contains(&value) {
            return None;
        }
    }
    Some(Operand::Int { value, ty })
}

/// The one type of two operands Rust requires to agree.
fn shared_type(
    left: Option<&'static str>,
    right: Option<&'static str>,
) -> Option<Option<&'static str>> {
    match (left, right) {
        (Some(left), Some(right)) => (left == right).then_some(Some(left)),
        (left, right) => Some(left.or(right)),
    }
}

/// The names an expression may read.
#[derive(Clone, Copy)]
enum Scope<'a> {
    /// The test body, through its `let` bindings.
    Test,
    /// The body of the wrapper at this position, through its parameters.
    Wrapper(usize, &'a BTreeMap<String, Operand>),
    /// The owner's body, through its parameters and `let`s.
    Owner(&'a BTreeMap<String, Operand>),
}

struct Reading<'a> {
    /// The owner's name, then each forwarder's.
    names: Vec<&'a str>,
    /// The forwarders, in the order of `names` without the owner.
    wrappers: Vec<Option<Wrapper>>,
    owner: Option<OwnerVersions>,
    /// The owner's body, when `owner` does not hold what it returns.
    body_owner: Option<Rc<BodyOwner>>,
    /// The type the owner is a method of.
    receiver: Option<Rc<Receiver>>,
    /// The changed expression, baseline first.
    edit: Option<(ast::Expr, ast::Expr)>,
    test_body: &'a str,
    /// The assertion's text, read where it occurs once in the body.
    assertion: &'a str,
    /// Each local's initializer, read once.
    initializers: RefCell<BTreeMap<String, Option<String>>>,
    helper_ignores_argument: &'a dyn Fn(&str) -> bool,
    constants: Rc<Constants>,
    /// The structs and enums of the owner's file.
    types: Rc<Types>,
    calls: Calls,
    exits: Exits,
}

impl<'a> Reading<'a> {
    /// The reading of `oracle_text` in `test`, with neither version of the
    /// owner in it yet. `None` when the test does not name one of the
    /// functions, or may give the name another meaning.
    fn of(
        owner: &'a FunctionSummary,
        forwarders: &[&'a FunctionSummary],
        test: &'a TestSummary,
        oracle_text: &'a str,
        files: OperandFiles<'a>,
    ) -> Option<Self> {
        let names: Vec<&str> = std::iter::once(owner)
            .chain(forwarders.iter().copied())
            .map(|function| function.name.as_str())
            .collect();
        if !names.iter().any(|name| test.body.contains(name))
            || names.iter().any(|name| {
                test.let_bindings
                    .iter()
                    .any(|binding| binding.name == *name)
                    || super::body_declares_same_name_fn(test, name)
                    || super::body_imports_same_name(test, name)
            })
        {
            return None;
        }
        Some(Self {
            names,
            wrappers: forwarders
                .iter()
                .map(|wrapper| Wrapper::read(wrapper, &files.types()))
                .collect(),
            owner: None,
            body_owner: None,
            receiver: None,
            edit: None,
            test_body: test.body.as_str(),
            assertion: oracle_text.trim(),
            initializers: RefCell::default(),
            exits: Exits::default(),
            helper_ignores_argument: files.helper_ignores_argument,
            constants: Rc::default(),
            types: files.types(),
            calls: Calls::of(
                files
                    .owner_source
                    .zip(files.owner_file_changed_lines)
                    .map(|(source, changed)| FileFunctions::of(source, changed)),
                (test.file != owner.file).then(|| test.body.as_str().to_string()),
            ),
        })
    }
}

impl Reading<'_> {
    fn types(&self) -> &Types {
        &self.types
    }

    /// Whether each of `operands` has one value on both versions. `None` when
    /// one of them is not read.
    fn agree(&self, operands: &[super::ResolvedOperand]) -> Option<bool> {
        let mut current = Vec::new();
        let mut alike = true;
        for operand in operands {
            let operand = parse_operand(operand.binding.as_deref().unwrap_or(&operand.text))?;
            let (changed, unchanged) = self.on_both(&operand)?;
            alike &= changed.same(&unchanged);
            current.push(changed);
        }
        // `assert_eq!(tier(10), Tier::Bronze)` where the run gives
        // `Tier::Silver`: the test does not pass, so its value is not read.
        let fails = matches!(&current[..], [left, right] if left.is_another_variant(right))
            && !["_ne!", "!="]
                .iter()
                .any(|not| self.assertion.contains(not));
        (!fails).then_some(alike)
    }

    /// Whether one of `operands` is read and has two values. A call that is not
    /// read may have one.
    fn tells_apart(&self, operands: &[super::ResolvedOperand]) -> bool {
        operands.iter().any(|operand| {
            parse_operand(operand.binding.as_deref().unwrap_or(&operand.text))
                .and_then(|operand| self.on_both(&operand))
                .is_some_and(|(changed, unchanged)| {
                    changed.is_read() && unchanged.is_read() && !changed.same(&unchanged)
                })
        })
    }

    fn call_tokens(&self, text: &str) -> usize {
        let masked = mask_comments_and_strings(text);
        self.names
            .iter()
            .map(|name| count_name_tokens(&masked, name))
            .sum()
    }

    /// Whether `text`, or a local it names, calls one of the functions.
    fn may_hold_call(&self, text: &str, depth: usize) -> bool {
        self.call_tokens(text) > 0
            || (depth < MAX_DEPTH
                && parse_operand(text).is_some_and(|expr| {
                    local_reads(&expr).any(|name| {
                        self.initializer(&name)
                            .is_some_and(|text| self.may_hold_call(&text, depth + 1))
                    })
                }))
    }

    /// The initializer of `name` when one immutable `let` before the
    /// assertion is its only possible binding: a loop, closure or pattern
    /// variable of the same name may hold another value, and a `cfg` may
    /// remove the `let`.
    fn initializer(&self, name: &str) -> Option<String> {
        if let Some(known) = self.initializers.borrow().get(name) {
            return known.clone();
        }
        let read = || {
            let at = single_occurrence(self.test_body, self.assertion)?;
            (!names_a_cfg(self.test_body)
                && test_has_one_immutable_let_before(self.test_body, name, at))
            .then(|| let_initializer_at(self.test_body, name, Some(at)))?
            // `let seen: HashSet<_> = ..` holds other values than it is given.
            .filter(|_| !declares_a_collection(self.test_body, name))
        };
        let initializer = read();
        self.initializers
            .borrow_mut()
            .insert(name.to_string(), initializer.clone());
        initializer
    }

    /// Whether some expression from the call out to `operand` has one value
    /// on both versions while the call has two. A changed condition can also
    /// pick another branch that returns the same value: see
    /// [`asserted_operand_hides_change`]. `None` when `operand` does not hold
    /// exactly one readable call, or one local that holds it and is read any
    /// number of times.
    fn collapses(&self, operand: &ast::Expr, depth: usize) -> Option<bool> {
        if depth >= MAX_DEPTH {
            return None;
        }
        let calls: Vec<ast::Expr> = operand
            .syntax()
            .descendants()
            .filter_map(ast::CallExpr::cast)
            .filter(|call| self.callee(call).is_some())
            .map(ast::Expr::CallExpr)
            .collect();
        // A name outside a parsed call (a macro's tokens, a path, a function
        // passed by value) may be another call. A module may share the
        // function's name (`discount::discount(100)`).
        let read: usize = calls
            .iter()
            .filter_map(|call| match call {
                ast::Expr::CallExpr(call) => call.expr(),
                _ => None,
            })
            .map(|callee| self.call_tokens(&callee.syntax().text().to_string()))
            .sum();
        if read != self.call_tokens(&operand.syntax().text().to_string()) {
            return None;
        }
        let mut sources = calls;
        let mut holds_masked_local = false;
        for read in operand
            .syntax()
            .descendants()
            .filter_map(ast::PathExpr::cast)
        {
            let read = ast::Expr::PathExpr(read);
            let Some(initializer) = plain_name(&read).and_then(|name| self.initializer(&name))
            else {
                continue;
            };
            if !self.may_hold_call(&initializer, depth + 1) {
                continue;
            }
            // A local that hides the change is one value on both versions, so
            // it says nothing about another call beside it.
            if self.collapses(&parse_operand(&initializer)?, depth + 1)? {
                holds_masked_local = true;
            } else {
                sources.push(read);
            }
        }
        let source = match sources.as_slice() {
            [] if holds_masked_local => return Some(true),
            [source] => source,
            // `r * r` reads one value twice. Two calls stay two sources.
            [source, others @ ..]
                if plain_name(source).is_some()
                    && others
                        .iter()
                        .all(|other| plain_name(other) == plain_name(source)) =>
            {
                source
            }
            _ => return None,
        };
        let (changed, unchanged) = self.on_both(source)?;
        if changed.same(&unchanged) {
            return self.reaches_the_edit(source, 0).then_some(true);
        }
        let whole = operand.syntax().text_range();
        // Every expression on the way out has to be read: one that is not may
        // panic on one version only (`{ let _ = 95 - owner(100); 7 }`).
        Some(
            source
                .syntax()
                .ancestors()
                .skip(1)
                .take_while(|node| whole.contains_range(node.text_range()))
                .filter_map(ast::Expr::cast)
                .map_while(|around| Some((self.on_both(&around)?, around)))
                .any(|((changed, unchanged), around)| {
                    // Beside `r.min(1)`, another read of `r` may still show
                    // the change.
                    let range = around.syntax().text_range();
                    changed.same(&unchanged)
                        && sources
                            .iter()
                            .all(|read| range.contains_range(read.syntax().text_range()))
                }),
        )
    }

    /// Whether `operand`, or the local it names, holds one call of the owner
    /// and passes it `arguments`.
    fn holds_call_with(
        &self,
        operand: &ast::Expr,
        (arguments, by_path): (&[String], bool),
        depth: usize,
    ) -> bool {
        if depth >= MAX_DEPTH {
            return false;
        }
        let mut calls = operand
            .syntax()
            .descendants()
            .filter_map(ast::CallExpr::cast)
            .filter(|call| {
                // A path may name another function unless it was resolved.
                self.callee(call) == Some(0)
                    && (by_path
                        || call
                            .expr()
                            .is_some_and(|callee| plain_name(&callee).is_some()))
            });
        if let Some(call) = calls.next() {
            let plain = |text: &str| text.split_whitespace().collect::<String>();
            return calls.next().is_none()
                && call.arg_list().is_some_and(|list| {
                    list.args()
                        .map(|argument| plain(&argument.syntax().text().to_string()))
                        .eq(arguments.iter().map(|argument| plain(argument)))
                });
        }
        local_reads(operand)
            .filter_map(|name| parse_operand(&self.initializer(&name)?))
            .any(|value| self.holds_call_with(&value, (arguments, by_path), depth + 1))
    }

    /// Whether the changed condition answers differently on the two versions
    /// at the arguments of the owner's own call in `source`.
    fn reaches_the_edit(&self, source: &ast::Expr, depth: usize) -> bool {
        if depth >= MAX_DEPTH {
            return false;
        }
        match source {
            ast::Expr::CallExpr(call) if self.callee(call) == Some(0) => {
                self.body_owner.as_ref().is_some_and(|owner| {
                    call.arg_list()
                        .and_then(|list| {
                            list.args()
                                .map(|argument| {
                                    self.eval(&argument, Version::Current, Scope::Test, 0)
                                })
                                .collect::<Option<Vec<_>>>()
                        })
                        .zip(self.edit.as_ref())
                        .is_some_and(|(arguments, edit)| {
                            owner.condition_differs(self, edit, arguments)
                        })
                })
            }
            // A local: the one call that its initializer holds.
            ast::Expr::PathExpr(_) => plain_name(source)
                .and_then(|name| self.initializer(&name))
                .and_then(|text| parse_operand(&text))
                .is_some_and(|value| self.reaches_the_edit(&value, depth + 1)),
            _ => false,
        }
    }

    fn on_both(&self, expr: &ast::Expr) -> Option<(Operand, Operand)> {
        self.eval(expr, Version::Current, Scope::Test, 0)
            .zip(self.eval(expr, Version::Baseline, Scope::Test, 0))
    }

    /// The position in `names` of the callee of a bare or a path call.
    ///
    /// The path (`app::owner(100)`, #20208) is not resolved: it is read as
    /// this function because the reading can only withhold credit.
    fn callee(&self, call: &ast::CallExpr) -> Option<usize> {
        let name = plain_path_segment(&call.expr()?)?;
        self.names.iter().position(|known| *known == name)
    }

    fn eval(
        &self,
        expr: &ast::Expr,
        version: Version,
        scope: Scope<'_>,
        depth: usize,
    ) -> Option<Operand> {
        // `#[cfg(any())] 7` may not be there at all.
        if depth > MAX_DEPTH * 4 || is_attributed(expr.syntax()) {
            return None;
        }
        let eval = |expr: Option<ast::Expr>| self.eval(&expr?, version, scope, depth + 1);
        if let (Scope::Owner(_), ast::Expr::PathExpr(path)) = (scope, expr)
            && self.body_owner.is_some()
            && path.path().is_some_and(|path| path.qualifier().is_some())
            && let Some(value) = self.constant(&path.syntax().text().to_string(), version, depth)
        {
            return Some(value);
        }
        if self.body_owner.is_some()
            && let Some(value) = self.of_a_type(expr, version, scope, depth)
        {
            return value;
        }
        if self.body_owner.is_some()
            && let Some(value) = body_owner::standard_value(expr, &eval)
        {
            return value;
        }
        match expr {
            ast::Expr::ParenExpr(paren) => eval(paren.expr()),
            ast::Expr::Literal(literal) => literal_value(literal),
            ast::Expr::PathExpr(_) => {
                let name = plain_name(expr)?;
                match scope {
                    Scope::Test => match self.initializer(&name) {
                        Some(initializer) => eval(parse_operand(&initializer)),
                        None => self
                            .constant(&name, version, depth)
                            .or_else(|| self.types.unit(&name)),
                    },
                    Scope::Wrapper(_, names) => names.get(&name).cloned(),
                    Scope::Owner(names) => names
                        .get(&name)
                        .cloned()
                        .or_else(|| self.constant(&name, version, depth))
                        .or_else(|| self.types.unit(&name)),
                }
            }
            // The value of `*t.lock().unwrap()`, a list's too.
            ast::Expr::PrefixExpr(prefix)
                if prefix.op_kind() == Some(ast::UnaryOp::Deref)
                    && prefix.expr().is_some_and(|of| locks::opens(&of).is_some()) =>
            {
                eval(prefix.expr())
            }
            ast::Expr::PrefixExpr(prefix) => negate(prefix.op_kind()?, eval(prefix.expr())?),
            ast::Expr::CastExpr(cast) => {
                let to = cast.ty()?.syntax().text().to_string();
                let value = eval(cast.expr())?;
                let value = match &value {
                    // `Kind::High as i32`.
                    Operand::Path(path) => integer(self.types.number(path)?, None)?,
                    _ => value,
                };
                Float::cast(&value, &to).or_else(|| cast_value(value, Scalar::named(&to)?))
            }
            ast::Expr::BinExpr(binary) => {
                let op = binary.op_kind()?;
                let left = eval(binary.lhs())?;
                if let (BinaryOp::LogicOp(logic), Operand::Bool(left)) = (op, &left)
                    && *left == (logic == LogicOp::Or)
                {
                    return Some(Operand::Bool(*left));
                }
                let right = eval(binary.rhs())?;
                if let Some(value) = durations::binary(op, &left, &right) {
                    return value;
                }
                if let (BinaryOp::CmpOp(op), Some(left), Some(right)) = (
                    op,
                    std_values::as_ordering(&left),
                    std_values::as_ordering(&right),
                ) {
                    return Some(Operand::Bool(compare(op, &left, &right)));
                }
                // `price + tax` runs the type's own `add`.
                if let (BinaryOp::ArithOp(op), Operand::Path(_) | Operand::Record(..)) = (op, &left)
                {
                    let name = match op {
                        ArithOp::Add => "add",
                        ArithOp::Sub => "sub",
                        ArithOp::Mul => "mul",
                        ArithOp::Div => "div",
                        ArithOp::Rem => "rem",
                        _ => return None,
                    };
                    return self.of_method(&left, name, version, &[right])?;
                }
                if let BinaryOp::CmpOp(CmpOp::Eq { negated }) = op
                    && let Operand::Path(of) | Operand::Record(of, _) = &left
                {
                    // Another path may name a constant of the type.
                    let (Operand::Path(other) | Operand::Record(other, _)) = &right else {
                        return None;
                    };
                    return (self.types.is_same_variant(of, other).is_some()
                        && self.types.is_compared_by_value(of)
                        && self.types.is_compared_by_value(other))
                    .then(|| Operand::Bool(left.same(&right) != negated));
                }
                let value = binary_value(op, left, right)?;
                // `(255 + 1) * 0` stops in a field of type `u8`, which the
                // literals do not say, so the result has to fit every type.
                let fits = match (scope, op, &value) {
                    (Scope::Owner(_), BinaryOp::ArithOp(_), Operand::Int { value, ty: None }) => {
                        i8::try_from(*value).is_ok_and(|value| value >= 0)
                    }
                    _ => true,
                };
                fits.then_some(value)
            }
            ast::Expr::IfExpr(branch) => {
                let mut bound = Bound::new();
                if self.holds(&branch.condition()?, version, scope, depth, &mut bound)? {
                    let block = ast::Expr::BlockExpr(branch.then_branch()?);
                    self.eval_with(&block, version, scope, depth, &bound)
                } else {
                    match branch.else_branch()? {
                        ast::ElseBranch::Block(block) => eval(Some(ast::Expr::BlockExpr(block))),
                        ast::ElseBranch::IfExpr(nested) => eval(Some(ast::Expr::IfExpr(nested))),
                    }
                }
            }
            ast::Expr::BlockExpr(block)
                if let Scope::Owner(names) = scope
                    && self.body_owner.is_some()
                    && block_tail(block).is_none() =>
            {
                body_owner::block_value(self, version, block, names)
            }
            ast::Expr::BlockExpr(block) => eval(match scope {
                // A literal does not depend on the statements before it.
                Scope::Test => block_tail(block).or_else(|| {
                    block
                        .modifier()
                        .is_none()
                        .then(|| block.stmt_list()?.tail_expr())?
                        .filter(|tail| matches!(tail, ast::Expr::Literal(_)))
                }),
                Scope::Wrapper(..) | Scope::Owner(_) => block_tail(block),
            }),
            ast::Expr::MatchExpr(matched) => {
                let arms: Vec<_> = matched.match_arm_list()?.arms().collect();
                // `match v { _ => e }` reads nothing of `v`.
                if let [arm] = arms.as_slice()
                    && let (ast::Pat::WildcardPat(_), None) = (arm.pat()?, arm.guard())
                {
                    return eval(arm.expr());
                }
                self.body_owner.as_ref()?;
                let value = eval(matched.expr())?;
                let (chosen, bound) = self.arm_for(matched, &value, version, scope, depth)?;
                self.eval_with(&chosen, version, scope, depth, &bound)
            }
            ast::Expr::TryExpr(question) if early_exits::may_leave(self, scope) => {
                early_exits::tried(self, question, eval(question.expr())?)
            }
            ast::Expr::ReturnExpr(returned) if early_exits::may_leave(self, scope) => {
                self.exits.leave(eval(returned.expr())?)
            }
            ast::Expr::TupleExpr(tuple) => tuple
                .fields()
                .map(|field| eval(Some(field)))
                .collect::<Option<Vec<_>>>()
                .map(Operand::List),
            ast::Expr::ArrayExpr(array) => match array.kind() {
                ast::ArrayExprKind::ElementList(elements) => elements
                    .map(|element| eval(Some(element)))
                    .collect::<Option<Vec<_>>>()
                    .map(Operand::List),
                ast::ArrayExprKind::Repeat {
                    initializer,
                    repeat,
                } => match (eval(initializer)?, eval(repeat)?) {
                    (element, Operand::Int { value, .. }) => usize::try_from(value)
                        .ok()
                        .filter(|count| *count <= MAX_REPEATED)
                        .map(|count| Operand::List(vec![element; count])),
                    _ => None,
                },
            },
            ast::Expr::FieldExpr(field) => {
                let name = field.name_ref()?;
                match eval(field.expr())? {
                    Operand::Record(_, mut fields) => fields.remove::<str>(name.text()),
                    of => element(of, name.text().parse().ok()?),
                }
            }
            ast::Expr::IndexExpr(index) => {
                if let Some(ast::Expr::RangeExpr(range)) = index.index() {
                    let position = |at: Option<ast::Expr>| match at {
                        None => Some(None),
                        Some(at) => match eval(Some(at))? {
                            Operand::Int { value, .. } => usize::try_from(value).ok().map(Some),
                            _ => None,
                        },
                    };
                    let start = position(range.start())?;
                    let end = match (position(range.end())?, range.op_kind()?) {
                        (Some(end), ast::RangeOp::Inclusive) => Some(end.checked_add(1)?),
                        (end, _) => end,
                    };
                    return part_read::slice(eval(index.base())?, start, end);
                }
                let at = eval(index.index())?;
                match (eval(index.base())?, at) {
                    (Operand::Keyed(entries), key) => entries.at(&key),
                    (of, Operand::Int { value, .. }) => element(of, usize::try_from(value).ok()?),
                    _ => None,
                }
            }
            ast::Expr::MethodCallExpr(call) => {
                if let (Scope::Owner(_), Some(value)) = (scope, self.exits.taken(call)) {
                    return Some(value);
                }
                if let Some((lock, field)) = locks::opens(expr)
                    && let Some(Operand::Record(_, mut held)) = eval(Some(lock))
                    && let Some(value) = held.remove(field)
                {
                    return Some(value);
                }
                let name = call.name_ref()?;
                // `.sum::<u64>()`: any other method's type argument may
                // choose what it does.
                let chosen = match call.generic_arg_list() {
                    None if name.text() == "parse" && early_exits::may_leave(self, scope) => {
                        early_exits::parse_target(call)
                    }
                    None => None,
                    Some(list)
                        if matches!(name.text(), "sum" | "product" | "collect" | "parse") =>
                    {
                        let mut arguments = list.generic_args();
                        let (Some(ast::GenericArg::TypeArg(of)), None) =
                            (arguments.next(), arguments.next())
                        else {
                            return None;
                        };
                        Some(of.ty()?)
                    }
                    Some(_) => return None,
                };
                let receiver = eval(call.receiver())?;
                // A slice has no such method, so a crate trait answers there.
                if matches!(receiver, Operand::Vector(_) | Operand::List(_))
                    && body_owner::only_iterators_have(name.text())
                    && !early_exits::is_iterator(&call.receiver()?)
                {
                    return None;
                }
                let none = BTreeMap::new();
                let names = match scope {
                    Scope::Owner(names) => Some(names),
                    // A closure of the test reads its argument and constants;
                    // any other name in it leaves the call unread.
                    Scope::Test if self.body_owner.is_some() => Some(&none),
                    Scope::Test | Scope::Wrapper(..) => None,
                };
                if let Some((plain, run)) = closures::function_argument(call)
                    && let Some(names) = names.or_else(|| run.reads_nothing().then_some(&none))
                {
                    let plain: Vec<Operand> = plain
                        .into_iter()
                        .map(|argument| eval(Some(argument)))
                        .collect::<Option<_>>()?;
                    return closures::applied(name.text(), &receiver, &plain, &|given| {
                        run.at(self, version, names, depth, given)
                    });
                }
                let arguments = call
                    .arg_list()?
                    .args()
                    .map(|argument| eval(Some(argument)))
                    .collect::<Option<Vec<_>>>()?;
                if let (Scope::Test, Some(declared), Some(body)) =
                    (scope, &self.receiver, &self.body_owner)
                    && self
                        .names
                        .first()
                        .is_some_and(|owner| *owner == name.text())
                {
                    return body
                        .at(
                            self,
                            version,
                            Some(declared.shape().hold(receiver, false)?),
                            arguments,
                        )
                        .filter(|value| !value.is_rough());
                }
                if !matches!(scope, Scope::Wrapper(..))
                    && let Some(value) = self.of_method(&receiver, name.text(), version, &arguments)
                {
                    return value;
                }
                // `t.clone()` of an `Arc` is the same lock under a second name.
                if receiver.holds_lock() {
                    return None;
                }
                if let Some(value) = converted(name.text(), chosen.as_ref(), &receiver) {
                    return value;
                }
                let value = body_owner::container_method(name.text(), &receiver, &arguments)
                    .or_else(|| part_read::part_method(call, name.text(), &receiver, &arguments))
                    .or_else(|| durations::method(name.text(), &receiver, &arguments))
                    .or_else(|| method_value(name.text(), receiver.clone(), &arguments))
                    .or_else(|| std_values::method(name.text(), &receiver, &arguments))?;
                match chosen {
                    None => Some(value),
                    Some(of) => match (Scalar::named(&of.syntax().text().to_string()), value) {
                        (Some(Scalar::Int(of)), Operand::Int { value, ty }) => {
                            integer(value, shared_type(ty, Some(of))?)
                        }
                        (None, Operand::Float(value)) => {
                            let of = float::Width::named(&of.syntax().text().to_string())?;
                            value.held(of).map(Operand::Float)
                        }
                        _ => None,
                    },
                }
            }
            ast::Expr::CallExpr(call) => {
                let arguments = || {
                    call.arg_list()?
                        .args()
                        .map(|argument| eval(Some(argument)))
                        .collect::<Option<Vec<_>>>()
                };
                match scope {
                    Scope::Test => {
                        if let Some(position) = self.callee(call) {
                            return match arguments() {
                                // A call that is read and has no value may
                                // panic, which the assertion does notice.
                                Some(given) if self.is_read(position) => {
                                    self.call(position, given, version, depth)
                                }
                                Some(given) if self.body_owner.is_some() => self
                                    .call(position, given, version, depth)
                                    .or(Some(Operand::Unread(version))),
                                _ => Some(Operand::Unread(version)),
                            };
                        }
                        if let Some(name) = plain_name(&call.expr()?)
                            && (self.helper_ignores_argument)(&name)
                        {
                            return Some(Operand::Constant(name));
                        }
                    }
                    // The chain resolved the wrapper's one call of the
                    // function below it, which a path may spell.
                    Scope::Wrapper(wrapper, _) => {
                        if last_segment(&call.expr()?)? == self.names[wrapper] {
                            return self.call(wrapper, arguments()?, version, depth);
                        }
                    }
                    Scope::Owner(_) => {}
                }
                let arguments = arguments()?;
                if let Scope::Owner(names) = scope
                    && let Some(name) = plain_name(&call.expr()?)
                    && let Some(run) = closures::held_closure(call, &name)
                {
                    return run.at(self, version, names, depth, &arguments);
                }
                if let (Scope::Test, Some(receiver)) = (scope, &self.receiver)
                    && let Some(value) =
                        receiver.constructed(self, version, &call.expr()?, arguments.clone())
                {
                    return Some(value);
                }
                if let Scope::Owner(names) = scope
                    && let Some(value) = self.of_file(&call.expr()?, names, version, &arguments)
                {
                    return value;
                }
                standard_call(call, &arguments).or_else(|| {
                    self.body_owner.as_ref()?;
                    body_owner::tuple_struct(call, arguments)
                })
            }
            _ => None,
        }
    }

    /// `expr` with the names a pattern binds in scope.
    fn eval_with(
        &self,
        expr: &ast::Expr,
        version: Version,
        scope: Scope<'_>,
        depth: usize,
        bound: &Bound,
    ) -> Option<Operand> {
        if bound.is_empty() {
            return self.eval(expr, version, scope, depth + 1);
        }
        self.eval(expr, version, Scope::Owner(&with(scope, bound)), depth + 1)
    }

    /// The value of `matches!(shape, Shape::Dot)` and of `Size { w, ..base }`.
    /// The outer `None` when `expr` is neither.
    fn of_a_type(
        &self,
        expr: &ast::Expr,
        version: Version,
        scope: Scope<'_>,
        depth: usize,
    ) -> Option<Option<Operand>> {
        match expr {
            ast::Expr::MacroExpr(invocation) => {
                let call = invocation.macro_call()?;
                (call.path()?.syntax().text() == "matches").then(|| {
                    let choice = as_a_match(&call.token_tree()?)?;
                    self.eval(&choice, version, scope, depth + 1)
                })
            }
            ast::Expr::RecordExpr(record) => {
                let list = record.record_expr_field_list()?;
                list.dotdot_token()?;
                Some(self.over_a_base(record, &list, version, scope, depth))
            }
            _ => None,
        }
    }

    fn over_a_base(
        &self,
        record: &ast::RecordExpr,
        list: &ast::RecordExprFieldList,
        version: Version,
        scope: Scope<'_>,
        depth: usize,
    ) -> Option<Operand> {
        let path = record.path()?.syntax().text().to_string();
        let base = list.spread()?;
        let is_default = matches!(&base, ast::Expr::CallExpr(call)
            if call.expr()?.syntax().text() == "Default::default");
        let shape = self.types.shape(&path)?;
        let base = if is_default {
            shape.default_value()?
        } else {
            self.eval(&base, version, scope, depth + 1)?
        };
        let Operand::Record(of, mut fields) = base else {
            return None;
        };
        if !self.types.is_same_struct(&path, &of) {
            return None;
        }
        for field in list.fields() {
            let name = field.field_name()?.text().to_string();
            // A field the base does not hold was left out as unread.
            let held = fields.get_mut(&name)?;
            *held = self.eval(&field.expr()?, version, scope, depth + 1)?;
        }
        Some(Operand::Record(path, fields))
    }

    /// Whether the owner and every wrapper up to `position` are evaluated.
    fn is_read(&self, position: usize) -> bool {
        self.owner.is_some()
            && self
                .wrappers
                .iter()
                .take(position)
                .all(|wrapper| wrapper.is_some())
    }

    /// The value the function at `position` in `names` returns.
    fn call(
        &self,
        position: usize,
        arguments: Vec<Operand>,
        version: Version,
        depth: usize,
    ) -> Option<Operand> {
        let Some(below) = position.checked_sub(1) else {
            if let Some(body) = &self.body_owner {
                return body
                    .at(self, version, None, arguments)
                    .filter(|value| !value.is_rough());
            }
            let arguments = arguments
                .into_iter()
                .map(|argument| match argument {
                    Operand::Int { value, .. } => Some(value),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            return self.owner.as_ref()?.at(version, &arguments);
        };
        let Some(wrapper) = self.wrappers.get(below)? else {
            // #21263: a function of the owner's file that does more than hand
            // on one expression is run as its other functions are.
            return self.run_of_file(self.names.get(position)?, version, &arguments);
        };
        if wrapper.parameters.len() != arguments.len() {
            return None;
        }
        let parameters = wrapper
            .parameters
            .iter()
            .zip(arguments)
            .map(|((name, declared), argument)| Some((name.clone(), declared.hold(argument)?)))
            .collect::<Option<BTreeMap<_, _>>>()?;
        self.eval(
            &wrapper.tail,
            version,
            Scope::Wrapper(below, &parameters),
            depth + 1,
        )
    }
}

/// What an assertion compares: the two sides of an equality, or the condition of
/// a bare `assert!(!f(0, false))`, which is compared with `true` (#21370).
fn compared_operands(oracle_text: &str, test_body: &str) -> Vec<super::ResolvedOperand> {
    let operands = invisibility_operands(oracle_text, test_body);
    if !operands.is_empty() {
        return operands;
    }
    crate::analysis::extract::outer_assertion_condition(oracle_text)
        .map(|condition| super::resolve_operands(vec![condition], oracle_text, test_body))
        .unwrap_or_default()
}

/// `matches!(value, pattern if guard)` as the `match` it stands for.
fn as_a_match(tokens: &ast::TokenTree) -> Option<ast::Expr> {
    let comma = tokens
        .syntax()
        .children_with_tokens()
        .find(|element| element.kind() == ra_ap_syntax::SyntaxKind::COMMA)?;
    let from = tokens.syntax().text_range().start();
    let at = usize::from(comma.text_range().start() - from);
    let text = tokens.syntax().text().to_string();
    let value = text.get(1..at)?;
    let pattern = text.get(at + 1..text.len().checked_sub(1)?)?;
    let pattern = pattern.trim().trim_end_matches(',');
    parse_operand(&format!(
        "match {value} {{ {pattern} => true, _ => false }}"
    ))
}

/// `text` as one whole expression. Text left after the first expression is no
/// syntax error to the parser, and `Parse::ok` panics on it, so the root is
/// cast here instead.
fn parse_operand(text: &str) -> Option<ast::Expr> {
    if rust_nesting_refusal(text).is_some() {
        return None;
    }
    let parse = ast::Expr::parse(text.trim(), ra_ap_syntax::Edition::CURRENT);
    if !parse.errors().is_empty() {
        return None;
    }
    strip_parens(ast::Expr::cast(parse.syntax_node())?)
}

/// Whether an attribute stands on `node`, so that it may be removed or changed.
fn is_attributed(node: &ra_ap_syntax::SyntaxNode) -> bool {
    node.children()
        .any(|child| ast::Attr::can_cast(child.kind()))
}

/// The bare names `expr` reads.
fn local_reads(expr: &ast::Expr) -> impl Iterator<Item = String> {
    expr.syntax()
        .descendants()
        .filter_map(ast::PathExpr::cast)
        .filter_map(|path| plain_name(&ast::Expr::PathExpr(path)))
}

/// Whether the block is a plain or an `unsafe` one, which gives the value of
/// its tail.
fn runs_in_place(block: &ast::BlockExpr) -> bool {
    matches!(
        block.modifier(),
        None | Some(ast::BlockModifier::Unsafe { .. })
    )
}

/// The value of a plain block that only holds one expression.
fn block_tail(block: &ast::BlockExpr) -> Option<ast::Expr> {
    if !runs_in_place(block) {
        return None;
    }
    let statements = block.stmt_list()?;
    if statements.statements().next().is_some() {
        return None;
    }
    statements.tail_expr()
}

fn declared_return(function_text: &str) -> Option<Scalar> {
    let parse = parse_clean_source_file_memoized(function_text)?;
    let function = parse
        .tree()
        .syntax()
        .descendants()
        .find_map(ast::Fn::cast)?;
    let returned = Scalar::named(&function.ret_type()?.ty()?.syntax().text().to_string())?;
    // The owner fold holds its arithmetic to no pointer-sized width.
    (!matches!(returned, Scalar::Int("usize" | "isize"))).then_some(returned)
}

/// The last name of a path of plain segments (`owner`, `app::fees::owner`).
/// A generic argument or a qualified type (`<Price as Discount>::owner`) names
/// something this module does not evaluate.
fn plain_path_segment(callee: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = callee else {
        return None;
    };
    std::iter::successors(path.path(), ast::Path::qualifier)
        .all(|path| {
            path.segment().is_some_and(|segment| {
                segment.name_ref().is_some() && segment.generic_arg_list().is_none()
            })
        })
        .then(|| last_segment(callee))?
}

fn last_segment(callee: &ast::Expr) -> Option<String> {
    let ast::Expr::PathExpr(path) = callee else {
        return None;
    };
    Some(path.path()?.segment()?.name_ref()?.text().to_string())
}

fn literal_value(literal: &ast::Literal) -> Option<Operand> {
    match literal.kind() {
        ast::LiteralKind::Bool(value) => Some(Operand::Bool(value)),
        ast::LiteralKind::IntNumber(number) => {
            let ty = match number.suffix() {
                None => None,
                Some(suffix) => match Scalar::named(suffix)? {
                    Scalar::Int(ty) => Some(ty),
                    Scalar::Bool => return None,
                },
            };
            integer(i128::try_from(number.value().ok()?).ok()?, ty)
        }
        ast::LiteralKind::FloatNumber(number) => Some(Operand::Float(Float::literal(
            number.value_string().parse().ok()?,
            number.suffix(),
        )?)),
        ast::LiteralKind::String(text) => Some(Operand::Text(text.value().ok()?.into_owned())),
        _ => None,
    }
}

/// The element at `position` of a tuple or an array.
fn element(of: Operand, position: usize) -> Option<Operand> {
    match of {
        Operand::List(mut elements) | Operand::Vector(mut elements)
            if position < elements.len() =>
        {
            Some(elements.swap_remove(position))
        }
        _ => None,
    }
}

fn negate(op: ast::UnaryOp, value: Operand) -> Option<Operand> {
    match (op, value) {
        (ast::UnaryOp::Not, Operand::Bool(value)) => Some(Operand::Bool(!value)),
        (ast::UnaryOp::Neg, Operand::Int { value, ty })
            if ty.is_none_or(|ty| ty.starts_with('i')) =>
        {
            integer(value.checked_neg()?, ty)
        }
        // A reference is held as the value behind it.
        (
            ast::UnaryOp::Deref,
            value @ (Operand::Int { .. }
            | Operand::Bool(_)
            | Operand::Float(_)
            | Operand::Text(_)
            | Operand::Path(_)),
        ) => Some(value),
        (ast::UnaryOp::Neg, Operand::Float(value)) => Some(Operand::Float(value.negated())),
        _ => None,
    }
}

fn cast_value(value: Operand, to: Scalar) -> Option<Operand> {
    let Scalar::Int(to) = to else {
        return None;
    };
    let value = match value {
        Operand::Int { value, .. } => value,
        Operand::Bool(value) => i128::from(value),
        _ => return None,
    };
    match exact_range(Some(to)) {
        Some((low, high)) => integer(wrap_to_width(value, low, high), Some(to)),
        None => integer(value, Some(to)),
    }
}

fn binary_value(op: BinaryOp, left: Operand, right: Operand) -> Option<Operand> {
    match (op, left, right) {
        (BinaryOp::LogicOp(_), Operand::Bool(_), Operand::Bool(right)) => {
            // The left side did not decide the result.
            Some(Operand::Bool(right))
        }
        (BinaryOp::CmpOp(op), Operand::Bool(left), Operand::Bool(right)) => {
            Some(Operand::Bool(compare(op, &left, &right)))
        }
        (BinaryOp::CmpOp(op), Operand::Text(left), Operand::Text(right)) => {
            Some(Operand::Bool(compare(op, &left, &right)))
        }
        (
            BinaryOp::CmpOp(op),
            Operand::Int { value: left, ty },
            Operand::Int {
                value: right,
                ty: other,
            },
        ) => {
            let ty = shared_type(ty, other)?;
            integer(left, ty)?;
            integer(right, ty)?;
            Some(Operand::Bool(compare(op, &left, &right)))
        }
        (BinaryOp::ArithOp(op), Operand::Bool(left), Operand::Bool(right)) => match op {
            ArithOp::BitAnd => Some(Operand::Bool(left & right)),
            ArithOp::BitOr => Some(Operand::Bool(left | right)),
            ArithOp::BitXor => Some(Operand::Bool(left ^ right)),
            _ => None,
        },
        (
            BinaryOp::ArithOp(op),
            Operand::Int { value: left, ty },
            Operand::Int {
                value: right,
                ty: other,
            },
        ) => {
            if matches!(op, ArithOp::Shl | ArithOp::Shr) {
                return shift(op, left, ty, right);
            }
            let ty = shared_type(ty, other)?;
            integer(left, ty)?;
            integer(right, ty)?;
            let value = match op {
                ArithOp::Add => left.checked_add(right)?,
                ArithOp::Sub => left.checked_sub(right)?,
                ArithOp::Mul => left.checked_mul(right)?,
                ArithOp::Div => divide(left, right, ty, i128::checked_div)?,
                ArithOp::Rem => divide(left, right, ty, i128::checked_rem)?,
                ArithOp::BitAnd => left & right,
                ArithOp::BitOr => left | right,
                ArithOp::BitXor => left ^ right,
                ArithOp::Shl | ArithOp::Shr => return None,
            };
            integer(value, ty)
        }
        (op, Operand::Float(left), Operand::Float(right)) => Float::binary(op, left, right),
        _ => None,
    }
}

fn compare<T: Ord>(op: CmpOp, left: &T, right: &T) -> bool {
    match op {
        CmpOp::Eq { negated } => (left == right) != negated,
        CmpOp::Ord { ordering, strict } => match (ordering, strict) {
            (Ordering::Less, true) => left < right,
            (Ordering::Less, false) => left <= right,
            (Ordering::Greater, true) => left > right,
            (Ordering::Greater, false) => left >= right,
        },
    }
}

/// A shift of a value whose type's width is known, by less than that width.
fn shift(op: ArithOp, value: i128, ty: Option<&'static str>, by: i128) -> Option<Operand> {
    let (low, high) = exact_range(ty)?;
    let by = u32::try_from(by).ok()?;
    if by >= (high - low + 1).trailing_zeros() {
        return None;
    }
    let shifted = match op {
        ArithOp::Shr => value >> by,
        // At most 64 bits shifted by at most 63 fit an `i128`.
        _ => wrap_to_width(value << by, low, high),
    };
    integer(shifted, ty)
}

/// A division, unless it panics: by zero, or the type's minimum by -1.
fn divide(
    left: i128,
    right: i128,
    ty: Option<&'static str>,
    by: fn(i128, i128) -> Option<i128>,
) -> Option<i128> {
    if right == -1 && exact_range(ty).is_none_or(|(low, _)| low == left) {
        return None;
    }
    by(left, right)
}

/// `Some(a)`, or a free function of the standard library over evaluated
/// arguments: `u32::min(a, b)`, `std::cmp::min(a, b)`.
fn standard_call(call: &ast::CallExpr, arguments: &[Operand]) -> Option<Operand> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path: String = callee
        .syntax()
        .text()
        .to_string()
        .split_whitespace()
        .collect();
    if let ("Some", [payload]) = (path.as_str(), arguments) {
        return Some(Operand::Maybe(Some(Box::new(payload.clone()))));
    }
    if let Some(value) = body_owner::standard_constructor(&path, arguments) {
        return Some(value);
    }
    if let Some(value) = durations::built(&path, arguments) {
        return Some(value);
    }
    let (scope, name) = path.rsplit_once("::")?;
    if let (
        "from_str_radix",
        Some(Scalar::Int(to)),
        [Operand::Text(text), Operand::Int { value, .. }],
    ) = (name, Scalar::named(scope), arguments)
    {
        return std_values::parsed(text, to, Some(u32::try_from(*value).ok()?));
    }
    if let (Some(width), Some((receiver @ Operand::Float(_), rest))) =
        (float::Width::named(scope), arguments.split_first())
    {
        // `f64::max(a, b)`
        let Operand::Float(value) = receiver else {
            return None;
        };
        return value.held(width)?.method(name, rest);
    }
    let (receiver, rest) = arguments.split_first()?;
    let Operand::Int { value, ty } = receiver.clone() else {
        return None;
    };
    let receiver = match scope {
        "std::cmp" | "core::cmp" if matches!(name, "min" | "max") => receiver.clone(),
        _ => match Scalar::named(scope)? {
            // `i64::from(n)` compiles only where every value fits.
            Scalar::Int(named) if name == "from" && rest.is_empty() => {
                return integer(value, Some(named));
            }
            Scalar::Int(named) if name == "try_from" && rest.is_empty() => {
                return std_values::tried(value, named);
            }
            Scalar::Int(named) => integer(value, shared_type(ty, Some(named))?)?,
            Scalar::Bool => return None,
        },
    };
    method_value(name, receiver.clone(), rest).or_else(|| std_values::method(name, &receiver, rest))
}

/// `collect()` and `parse::<T>()`, whose type argument says what they give.
/// The outer `None` when `name` is neither.
fn converted(name: &str, to: Option<&ast::Type>, receiver: &Operand) -> Option<Option<Operand>> {
    match (name, receiver) {
        ("parse", Operand::Text(text)) => {
            Some(to.and_then(|to| std_values::parsed(text, &to.syntax().text().to_string(), None)))
        }
        // The caller holds what an unnamed target gives by the type it declares.
        ("collect", Operand::Vector(_)) => {
            let Some(to) = to else {
                return Some(Some(receiver.clone()));
            };
            let declared = body_owner::Declared::read(to, &|_| None);
            Some(match declared {
                body_owner::Declared::Other => None,
                declared => declared.hold(receiver.clone()),
            })
        }
        _ => None,
    }
}

/// A standard method of an evaluated value. Inherent methods win over any
/// trait's, and a second `min`, `max`, `clamp` or `to_string` in scope would
/// not compile, so the name settles the method.
fn method_value(name: &str, receiver: Operand, arguments: &[Operand]) -> Option<Operand> {
    if let Operand::Float(value) = receiver {
        return value.method(name, arguments);
    }
    if arguments.is_empty() {
        return match (name, &receiver) {
            ("clone", _) => Some(receiver),
            // Standard conversions of an integer keep its value.
            ("into", Operand::Int { value, .. }) => integer(*value, None),
            ("to_string", Operand::Int { value, .. }) => Some(Operand::Text(value.to_string())),
            ("to_string", Operand::Bool(value)) => Some(Operand::Text(value.to_string())),
            ("len", Operand::Text(text)) => {
                integer(i128::try_from(text.len()).ok()?, Some("usize"))
            }
            ("is_empty", Operand::Text(text)) => Some(Operand::Bool(text.is_empty())),
            ("is_some", Operand::Maybe(value)) => Some(Operand::Bool(value.is_some())),
            ("is_none", Operand::Maybe(value)) => Some(Operand::Bool(value.is_none())),
            ("unwrap", Operand::Maybe(Some(value))) => Some(value.as_ref().clone()),
            ("is_power_of_two", Operand::Int { value, ty })
                if ty.is_some_and(|ty| ty.starts_with('u')) =>
            {
                Some(Operand::Bool(value.count_ones() == 1))
            }
            (_, Operand::Int { value, ty }) if ty.is_some_and(|ty| ty.starts_with('i')) => {
                match name {
                    "signum" => integer(value.signum(), *ty),
                    "is_positive" => Some(Operand::Bool(*value > 0)),
                    "is_negative" => Some(Operand::Bool(*value < 0)),
                    "abs" => integer(value.checked_abs()?, *ty),
                    _ => None,
                }
            }
            _ => None,
        };
    }
    let Operand::Int { value, ty } = receiver else {
        return None;
    };
    let integers = arguments
        .iter()
        .map(|argument| match argument {
            Operand::Int { value, ty } => Some((*value, *ty)),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    if name == "pow" {
        let [(exponent, _)] = integers.as_slice() else {
            return None;
        };
        return integer(value.checked_pow(u32::try_from(*exponent).ok()?)?, ty);
    }
    let ty = integers
        .iter()
        .try_fold(ty, |ty, (_, other)| shared_type(ty, *other))?;
    integer(value, ty)?;
    for (argument, _) in &integers {
        integer(*argument, ty)?;
    }
    match (name, integers.as_slice()) {
        ("clamp", [(low, _), (high, _)]) if low <= high => integer(value.clamp(*low, *high), ty),
        ("min", [(other, _)]) => integer(value.min(*other), ty),
        ("max", [(other, _)]) => integer(value.max(*other), ty),
        ("rem_euclid", [(other, _)]) => {
            integer(divide(value, *other, ty, i128::checked_rem_euclid)?, ty)
        }
        ("div_euclid", [(other, _)]) => {
            integer(divide(value, *other, ty, i128::checked_div_euclid)?, ty)
        }
        (_, [(other, _)]) => {
            let (rounding, operation) = name.split_once('_')?;
            let exact = match operation {
                "add" => value.checked_add(*other)?,
                "sub" => value.checked_sub(*other)?,
                "mul" => value.checked_mul(*other)?,
                "div" if rounding == "checked" && *other == 0 => {
                    return Some(Operand::Maybe(None));
                }
                "div" if rounding == "checked" => value.checked_div(*other)?,
                _ => return None,
            };
            let (low, high) = match exact_range(ty) {
                Some(range) => range,
                None => pointer_sized_range(ty?, rounding, exact)?,
            };
            match rounding {
                "saturating" => integer(exact.clamp(low, high), ty),
                "wrapping" => integer(wrap_to_width(exact, low, high), ty),
                "checked" => Some(Operand::Maybe(integer(exact, ty).map(Box::new))),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The range to round `exact` to for `usize` or `isize`, when every target
/// gives the same result: `exact` fits a 32-bit target, or it is below zero for
/// a `usize`, whose lowest value is the same on all of them.
fn pointer_sized_range(ty: &str, rounding: &str, exact: i128) -> Option<(i128, i128)> {
    let (low, high) = readable_range(ty)?;
    ((low..=high).contains(&exact) || (ty == "usize" && exact < 0 && rounding != "wrapping"))
        .then_some((low, high))
}

/// Whether a `let` of `body` declares `name` as a set, a map or a queue.
fn declares_a_collection(body: &str, name: &str) -> bool {
    body.split(&format!("let {name}:")).skip(1).any(|declared| {
        let ty = declared.split('=').next().unwrap_or_default();
        ["Set<", "Map<", "Heap<", "Deque<"]
            .iter()
            .any(|collection| ty.contains(collection))
    })
}

/// Whether an attribute in `body` may compile a statement out. `#[r#cfg(..)]`
/// and `# [cfg(..)]` are the same attribute.
fn names_a_cfg(body: &str) -> bool {
    let body: String = body.split_whitespace().collect();
    body.contains("#[cfg") || body.contains("#[r#cfg")
}

#[cfg(test)]
mod tests;
