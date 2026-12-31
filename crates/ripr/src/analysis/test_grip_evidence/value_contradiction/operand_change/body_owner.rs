//! #20307: the owner's value on each version when it returns something the
//! integer fold does not hold: a string, a vector, an `Option`, a `Result` or
//! a struct.
//!
//! `assert_eq!(tiers(10).len(), 2)` passes on both versions of `if n >= 10 {
//! vec!["bulk", "free-ship"] } else { vec!["std", "paid-ship"] }`: the changed
//! comparison picks another branch, and both branches have two elements. To
//! see that, both returned values have to be read, so the body is run on the
//! call's arguments: `let` statements, `if`, `match`, `for` and `while`, writes
//! to a local, a field or a `&mut` parameter, an `assert!` that holds, and a
//! tail whose taken branch is a value the evaluation reads. The constants and
//! functions it declares itself are read too (#21671).
//! Any other statement, and any name the body does not bind, leaves the
//! owner's value unread.

use super::agreement::{Seeds, combinations};
use super::containers::{Kind, constructor, write_entry};
use super::early_exits::take_out;
use super::float::{Float, Width};
use super::formatting::formatted;
use super::locks::{self, Guard};
use super::patterns::{Bound, with};
use super::types::{Named, Shape, Types, bare_name, bounded};
use super::{
    BTreeMap, Operand, Reading, Scalar, Scope, Version, binary_value, integer, is_attributed,
    literal_value, parse_clean_source_file_memoized, parse_operand, runs_in_place, shared_type,
};
use ra_ap_syntax::{
    AstNode, ast,
    ast::{
        BinaryOp, CmpOp, HasArgList, HasGenericArgs, HasGenericParams, HasLoopBody, HasName,
        HasTypeBounds, RangeItem,
    },
};
use std::rc::Rc;

/// The owner's body on each version.
pub(super) struct BodyOwner {
    current: Body,
    baseline: Body,
}

/// One function's body, with what it declares.
pub(super) struct Body {
    receiver: Option<Lent>,
    parameters: Vec<(String, Lent, Declared)>,
    returned: Declared,
    block: ast::BlockExpr,
    /// `N` of `[u32; N]`, with the position of the parameter that has it.
    lengths: Vec<(String, usize)>,
    /// The functions the body declares, by name.
    inner: BTreeMap<String, Rc<Body>>,
}

/// Whether a function may write the value it is given.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Lent {
    Read,
    /// `&mut`: the caller sees what the function writes.
    Written,
}

/// What a call leaves behind: the receiver, then each argument.
pub(super) struct Written {
    pub(super) receiver: Option<Operand>,
    pub(super) arguments: Vec<Operand>,
}

/// A type as its values are held: the integer type of a number inside it, and
/// the value `unwrap_or_default` gives for an `Option` that is `None`.
#[derive(Clone, Debug)]
pub(super) enum Declared {
    Scalar(Scalar),
    Float(Width),
    Text,
    Maybe(Box<Declared>),
    Outcome(Box<Declared>),
    List(Box<Declared>),
    /// `[u32; 3]`, whose length may be a parameter.
    Array(Box<Declared>, Option<usize>),
    Tuple(Vec<Declared>),
    /// One letter, held as a text of it.
    Char,
    /// `std::time::Duration`. A type of that name from another crate is built by
    /// calls that no reading knows.
    Duration,
    /// A set or a map, by its key and value.
    Keyed(Kind, Box<Declared>, Box<Declared>),
    /// A `Mutex` of a value.
    Lock(Box<Declared>),
    /// A heap or a set in another order, which is not read.
    Collection,
    /// A struct whose fields are read, or an enum.
    Record(Rc<Shape>),
    /// `&dyn Clock` or `impl Clock`: one of the file's types with that trait.
    Object(Vec<Rc<Shape>>),
    /// A type parameter that keeps the value the call spells.
    Any,
    Other,
}

/// How many turns of a loop are run.
const MAX_TURNS: usize = 256;

/// How a block ends for the arguments it is run on.
enum Exit {
    Returned(Operand),
    Tail(Operand),
    /// It ends without a value.
    Through,
    /// `break;`
    Broken,
    /// `continue;`
    Continued,
}

impl BodyOwner {
    pub(super) fn read(current: &str, baseline: &str, types: &Types) -> Option<Self> {
        Some(Self {
            current: Body::read(current, types)?,
            baseline: Body::read(baseline, types)?,
        })
    }

    /// Whether the changed expression is a condition over the parameters that
    /// answers differently on the two versions for `arguments`.
    pub(super) fn condition_differs(
        &self,
        reading: &Reading<'_>,
        (before, after): &(ast::Expr, ast::Expr),
        arguments: Vec<Operand>,
    ) -> bool {
        let Some(names) = self.current.bound(None, arguments) else {
            return false;
        };
        let answer = |condition: &ast::Expr| match reading.eval(
            condition,
            Version::Current,
            Scope::Owner(&names),
            0,
        ) {
            Some(Operand::Bool(answer)) => Some(answer),
            _ => None,
        };
        answer(before)
            .zip(answer(after))
            .is_some_and(|(before, after)| before != after)
    }

    /// The value `version` returns for `arguments`.
    pub(super) fn at(
        &self,
        reading: &Reading<'_>,
        version: Version,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        self.of(version).at(reading, version, receiver, arguments)
    }

    pub(super) fn of(&self, version: Version) -> &Body {
        match version {
            Version::Current => &self.current,
            Version::Baseline => &self.baseline,
        }
    }
}

impl BodyOwner {
    /// Whether the versions take the same parameters and some input gives them
    /// two values. The inputs are the numbers and texts `seeds` spells, and
    /// their neighbors.
    pub(super) fn separates(&self, reading: &Reading<'_>, seeds: &Seeds) -> bool {
        // A method's receiver is tried like a first argument.
        let is_method = self.current.receiver.is_some();
        let receivers = is_method.then(|| {
            reading
                .receiver
                .as_ref()
                .map(|of| of.shape().samples(seeds))
        });
        let parameters = self
            .current
            .parameters
            .iter()
            .map(|(_, _, declared)| Some(declared.samples(seeds)));
        let choices: Option<Vec<Vec<Operand>>> = receivers
            .into_iter()
            .chain(parameters)
            .map(|of| of.filter(|of| !of.is_empty()))
            .collect();
        choices.is_some_and(|choices| {
            combinations(&choices).any(|mut arguments| {
                let receiver = is_method.then(|| arguments.remove(0));
                let leaves = |version| {
                    let body = self.of(version);
                    let (receiver, arguments) = (receiver.clone(), arguments.clone());
                    if !body.writes_any() {
                        return Some(vec![body.at(reading, version, receiver, arguments)?]);
                    }
                    let written = body.written(reading, version, receiver, arguments)?;
                    Some(
                        written
                            .receiver
                            .into_iter()
                            .chain(written.arguments)
                            .collect(),
                    )
                };
                leaves(Version::Current)
                    .zip(leaves(Version::Baseline))
                    .is_some_and(|(changed, unchanged): (Vec<_>, Vec<_>)| {
                        changed.len() == unchanged.len()
                            && changed
                                .iter()
                                .zip(&unchanged)
                                .any(|(changed, unchanged)| !changed.same(unchanged))
                    })
            })
        })
    }

    /// Whether the current version writes a value its caller sees.
    pub(super) fn writes_any(&self) -> bool {
        self.current.writes_any()
    }
}

impl Body {
    /// The value the body returns, run on `receiver` and `arguments`.
    pub(super) fn at(
        &self,
        reading: &Reading<'_>,
        version: Version,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<Operand> {
        // A caller of this one does not see what the call writes.
        if self.writes_any() {
            return None;
        }
        let mut names = self.bound(receiver, arguments)?;
        // A lock is written through `&self` too, and a returned one is the
        // caller's under a second name.
        let before = names
            .values()
            .any(Operand::holds_lock)
            .then(|| names.clone());
        let value = match self.run(reading, version, &mut names)? {
            Exit::Returned(value) | Exit::Tail(value) => self.returned.hold_whole(value)?,
            Exit::Through | Exit::Broken | Exit::Continued => return None,
        };
        let is_settled = before.is_none_or(|before| before == names && !value.holds_lock());
        is_settled.then_some(value)
    }

    /// Run the block with the functions it declares at hand.
    fn run(
        &self,
        reading: &Reading<'_>,
        version: Version,
        names: &mut BTreeMap<String, Operand>,
    ) -> Option<Exit> {
        let outer = reading.calls.enter(&self.inner);
        let exit = run(reading, version, &self.block, names);
        reading.calls.leave(outer);
        exit
    }

    /// #20986: what a call on `receiver` and `arguments` leaves in them. `None`
    /// when the body holds a statement that is not read.
    pub(super) fn written(
        &self,
        reading: &Reading<'_>,
        version: Version,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<Written> {
        let mut names = self.bound(receiver, arguments)?;
        // One lock handed over twice is one value under two names.
        if names.values().filter(|held| held.holds_lock()).count() > 1 {
            return None;
        }
        self.run(reading, version, &mut names)?;
        Some(Written {
            receiver: names.remove("self"),
            arguments: self
                .parameters
                .iter()
                .map(|(name, _, declared)| declared.hold(names.remove(name)?))
                .collect::<Option<_>>()?,
        })
    }

    /// Whether the caller sees anything the function writes.
    pub(super) fn writes_any(&self) -> bool {
        self.receiver == Some(Lent::Written)
            || self
                .parameters
                .iter()
                .any(|(_, lent, _)| *lent == Lent::Written)
    }

    /// Whether the caller sees what the function writes to the parameter at
    /// `position`, or to `self`.
    pub(super) fn writes(&self, position: Option<usize>) -> bool {
        let lent = match position {
            None => self.receiver,
            Some(position) => self.parameters.get(position).map(|(_, lent, _)| *lent),
        };
        lent == Some(Lent::Written)
    }

    /// The type of the parameter at `position`.
    pub(super) fn parameter(&self, position: usize) -> Option<&Declared> {
        self.parameters
            .get(position)
            .map(|(_, _, declared)| declared)
    }

    fn bound(
        &self,
        receiver: Option<Operand>,
        arguments: Vec<Operand>,
    ) -> Option<BTreeMap<String, Operand>> {
        if arguments.len() != self.parameters.len() || receiver.is_some() != self.receiver.is_some()
        {
            return None;
        }
        let mut names = BTreeMap::new();
        names.extend(receiver.map(|receiver| (String::from("self"), receiver)));
        for ((name, _, declared), argument) in self.parameters.iter().zip(arguments) {
            // Only these are certain to hold the argument's value as the call
            // spells it.
            if !declared.is_typed() {
                return None;
            }
            names.insert(name.clone(), declared.hold(argument)?);
        }
        for (name, position) in &self.lengths {
            let (parameter, ..) = self.parameters.get(*position)?;
            let Some(Operand::Vector(held)) = names.get(parameter) else {
                return None;
            };
            let length = integer(i128::try_from(held.len()).ok()?, Some("usize"))?;
            names.insert(name.clone(), length);
        }
        Some(names)
    }

    /// `types` are the structs and enums of the function's file.
    pub(super) fn read(function_text: &str, types: &Types) -> Option<Self> {
        let parse = parse_clean_source_file_memoized(function_text)?;
        let function = parse
            .tree()
            .syntax()
            .descendants()
            .find_map(ast::Fn::cast)?;
        // An attribute in the body can remove a statement or a branch.
        if function
            .syntax()
            .descendants()
            .filter_map(ast::Attr::cast)
            .any(|attribute| attribute.syntax().parent().as_ref() != Some(function.syntax()))
        {
            return None;
        }
        let parameters_of_type = type_parameters(&function, types);
        let named = |name: &str| {
            parameters_of_type
                .get(name)
                .cloned()
                .or_else(|| types.named(name))
        };
        let writes_through_a_lock = locks::writes_through(&function);
        // A returned guard is a way to write that its caller has.
        let returns_a_guard = function.ret_type().is_some_and(|returned| {
            let returned = returned.syntax().text().to_string();
            returned.contains("MutexGuard")
        });
        if returns_a_guard {
            return None;
        }
        let list = function.param_list()?;
        let receiver = list.self_param();
        if receiver
            .as_ref()
            .is_some_and(|receiver| receiver.ty().is_some())
            || function.async_token().is_some()
        {
            return None;
        }
        let parameters = list
            .params()
            .map(|param| {
                let Some(ast::Pat::IdentPat(pattern)) = param.pat() else {
                    return None;
                };
                let name = plain_binding(&pattern)?;
                let ty = param.ty()?;
                let (lent, declared) = match ty {
                    ast::Type::RefType(reference) if reference.mut_token().is_some() => {
                        (Lent::Written, Declared::read(&reference.ty()?, &named))
                    }
                    ast::Type::RefType(_) if writes_through_a_lock => {
                        let declared = Declared::read(&ty, &named);
                        let lent = if declared.has_lock() {
                            Lent::Written
                        } else {
                            Lent::Read
                        };
                        (lent, declared)
                    }
                    ty => (Lent::Read, Declared::read(&ty, &named)),
                };
                Some((name, lent, declared))
            })
            .collect::<Option<Vec<_>>>()?;
        let block = function.body()?;
        let written = parameters
            .iter()
            .filter(|(_, lent, _)| *lent == Lent::Written)
            .map(|(name, ..)| name.as_str())
            .chain(["self"]);
        if keeps_a_reference(&block, &written.collect::<Vec<_>>()) {
            return None;
        }
        Some(Self {
            receiver: receiver.map(|receiver| {
                if receiver.amp_token().is_some()
                    && (receiver.mut_token().is_some() || writes_through_a_lock)
                {
                    Lent::Written
                } else {
                    Lent::Read
                }
            }),
            parameters,
            returned: match function.ret_type() {
                Some(returned) => Declared::read(&returned.ty()?, &named),
                None => Declared::Other,
            },
            lengths: lengths(&function, &list),
            inner: inner_functions(&block, types)?,
            block,
        })
    }
}

/// Whether a `let` of `block` may hold a reference to one of `lent`: a write
/// through it would change a value under another name.
fn keeps_a_reference(block: &ast::BlockExpr, lent: &[&str]) -> bool {
    block
        .syntax()
        .descendants()
        .filter_map(ast::LetStmt::cast)
        .filter_map(|binding| binding.initializer())
        .flat_map(|value| value.syntax().descendants().filter_map(ast::PathExpr::cast))
        .filter(|path| lent.contains(&path.syntax().text().to_string().as_str()))
        .any(|path| {
            path.syntax().parent().is_none_or(|around| {
                !(ast::FieldExpr::can_cast(around.kind())
                    || ast::IndexExpr::can_cast(around.kind())
                    || ast::MethodCallExpr::can_cast(around.kind())
                    || ast::PrefixExpr::can_cast(around.kind()))
            })
        })
}

/// The name a plain pattern binds.
pub(super) fn plain_binding(pattern: &ast::IdentPat) -> Option<String> {
    if pattern.ref_token().is_some() || pattern.pat().is_some() {
        return None;
    }
    Some(pattern.name()?.text().to_string())
}

impl Declared {
    /// Whether a value of this type is certain to be the one its literal
    /// spells: a number or a text, or a list or an `Option` of them.
    pub(super) fn is_typed(&self) -> bool {
        match self {
            Self::Scalar(_)
            | Self::Float(_)
            | Self::Text
            | Self::Char
            | Self::Duration
            | Self::Record(_)
            | Self::Object(_)
            | Self::Any => true,
            Self::List(element) | Self::Array(element, _) | Self::Maybe(element) => {
                !matches!(**element, Self::Outcome(_)) && element.is_typed()
            }
            Self::Keyed(kind, key, value) => key.is_typed() && (!kind.is_map() || value.is_typed()),
            Self::Tuple(parts) => parts.iter().all(Self::is_typed),
            Self::Lock(held) => held.is_typed(),
            Self::Outcome(_) | Self::Collection | Self::Other => false,
        }
    }

    /// Whether a value of this type is a lock, or a struct with one in a field.
    fn has_lock(&self) -> bool {
        match self {
            Self::Lock(..) => true,
            Self::Record(shape) => shape.has_lock(),
            _ => false,
        }
    }

    /// Whether `==` of two such values is that of their parts.
    pub(super) fn is_plain(&self) -> bool {
        match self {
            Self::Scalar(_) | Self::Text | Self::Char | Self::Duration => true,
            Self::List(element) | Self::Array(element, _) | Self::Maybe(element) => {
                element.is_plain()
            }
            Self::Tuple(parts) => parts.iter().all(Self::is_plain),
            _ => false,
        }
    }

    /// `named` gives the type a bare name stands for.
    pub(super) fn read(ty: &ast::Type, named: &Named<'_>) -> Self {
        if let Some(declared) = bare_name(ty).and_then(|name| named(&name)) {
            return declared;
        }
        let text = ty.syntax().text().to_string();
        if let Some(scalar) = Scalar::named(&text) {
            return Self::Scalar(scalar);
        }
        if let Some(width) = Width::named(&text) {
            return Self::Float(width);
        }
        if text == "char" {
            return Self::Char;
        }
        match ty {
            ast::Type::RefType(reference) if reference.mut_token().is_none() => {
                match reference.ty() {
                    Some(inner) if inner.syntax().text() == "str" => Self::Text,
                    Some(ast::Type::SliceType(slice)) => match slice.ty() {
                        Some(element) => Self::List(Box::new(Self::read(&element, named))),
                        None => Self::Other,
                    },
                    // A reference is held as the value behind it.
                    Some(inner) => Self::read(&inner, named),
                    None => Self::Other,
                }
            }
            ast::Type::ArrayType(array) => {
                let length = array
                    .const_arg()
                    .and_then(|length| length.syntax().text().to_string().parse().ok());
                match array.ty() {
                    Some(element) => Self::Array(Box::new(Self::read(&element, named)), length),
                    None => Self::Other,
                }
            }
            ast::Type::TupleType(parts) => Self::Tuple(
                parts
                    .fields()
                    .map(|part| Self::read(&part, named))
                    .collect(),
            ),
            ast::Type::ParenType(inner) => inner
                .ty()
                .map_or(Self::Other, |inner| Self::read(&inner, named)),
            ast::Type::ImplTraitType(bounds) => {
                bounded(bounds.type_bound_list().into_iter(), named)
            }
            ast::Type::DynTraitType(bounds) => bounded(bounds.type_bound_list().into_iter(), named),
            ast::Type::PathType(path) => {
                let Some(segment) = path.path().and_then(|path| path.segment()) else {
                    return Self::Other;
                };
                let name = segment.name_ref().map(|name| name.text().to_string());
                let payload = || {
                    let argument = segment.generic_arg_list()?.generic_args().next()?;
                    let ast::GenericArg::TypeArg(argument) = argument else {
                        return None;
                    };
                    Some(Box::new(Self::read(&argument.ty()?, named)))
                };
                match (name.as_deref(), payload()) {
                    (Some("String"), None) => Self::Text,
                    (Some("Duration"), None) => Self::Duration,
                    (Some("Option"), Some(payload)) => Self::Maybe(payload),
                    (Some("Result"), Some(payload)) => Self::Outcome(payload),
                    (Some("Vec" | "VecDeque"), Some(payload)) => Self::List(payload),
                    (Some("Box" | "Rc" | "Arc"), Some(payload)) => *payload,
                    (Some("Mutex"), Some(payload)) => Self::Lock(payload),
                    (Some("Cow"), _) if text.ends_with("str>") => Self::Text,
                    (Some(name), Some(key)) if let Some(kind) = Kind::named(name) => {
                        let value = || {
                            let argument = segment.generic_arg_list()?.generic_args().nth(1)?;
                            let ast::GenericArg::TypeArg(argument) = argument else {
                                return None;
                            };
                            Some(Self::read(&argument.ty()?, named))
                        };
                        Self::Keyed(kind, key, Box::new(value().unwrap_or(Self::Other)))
                    }
                    (
                        Some(
                            "HashSet" | "BTreeSet" | "HashMap" | "BTreeMap" | "VecDeque"
                            | "BinaryHeap" | "IndexSet" | "IndexMap" | "LinkedList",
                        ),
                        _,
                    ) => Self::Collection,
                    _ => Self::Other,
                }
            }
            _ => Self::Other,
        }
    }

    /// `value` as this type holds it. `None` when a number does not fit.
    pub(super) fn hold(&self, value: Operand) -> Option<Operand> {
        self.held(value, false)
    }

    /// `value` as a function returns it: with the fields whose type is not
    /// read, since the caller sees them too.
    pub(super) fn hold_whole(&self, value: Operand) -> Option<Operand> {
        self.held(value, true)
    }

    fn held(&self, value: Operand, whole: bool) -> Option<Operand> {
        Some(match (self, value) {
            (Self::Scalar(Scalar::Int(ty)), Operand::Int { value, ty: given }) => {
                integer(value, shared_type(given, Some(ty))?)?
            }
            (Self::Scalar(Scalar::Bool), value @ Operand::Bool(_))
            | (Self::Text, value @ Operand::Text(_)) => value,
            // `collect()` into a `String`.
            (Self::Text, Operand::Vector(parts)) => super::std_values::joined(&parts, "")?,
            (Self::Char, Operand::Text(text)) if text.chars().count() == 1 => Operand::Text(text),
            (Self::Duration, value) => super::durations::is_one(&value).then_some(value)?,
            // `collect()` into a `Result` or an `Option` of a list.
            (Self::Outcome(payload) | Self::Maybe(payload), Operand::Vector(values))
                if matches!(**payload, Self::List(_)) && !values.is_empty() =>
            {
                return self.held(super::std_values::all_or_first(&values)?, whole);
            }
            (Self::Float(width), Operand::Float(value)) => Operand::Float(value.held(*width)?),
            // `collect()` into a set or a map.
            (Self::Keyed(kind, ..), Operand::Vector(values)) => {
                return self.held(Operand::Keyed(kind.of(&values)?), whole);
            }
            (Self::Keyed(kind, key, value), Operand::Keyed(entries)) => {
                Operand::Keyed(entries.held_as(*kind, |held, is_key| {
                    if is_key { key } else { value }.held(held, whole)
                })?)
            }
            (Self::Keyed(..), _) | (_, Operand::Keyed(_))
                if !matches!(self, Self::Any | Self::Other) =>
            {
                return None;
            }
            (Self::Lock(held), value) => locks::closed(held.held(locks::opened(value)?, whole)?),
            (Self::Record(shape), value) => shape.hold(value, whole)?,
            (Self::Object(shapes), value) => shapes
                .iter()
                .find_map(|shape| shape.hold(value.clone(), whole))?,
            (Self::Any, value) => return value.is_read().then_some(value),
            (Self::Scalar(_) | Self::Float(_) | Self::Text | Self::Char | Self::Collection, _) => {
                return None;
            }
            (Self::Maybe(payload), Operand::Maybe(None)) => match payload.default_value() {
                Some(default) => Operand::Empty(Box::new(default)),
                None => Operand::Maybe(None),
            },
            (Self::Maybe(payload), Operand::Maybe(Some(value))) => {
                Operand::Maybe(Some(Box::new(payload.held(*value, whole)?)))
            }
            (Self::Outcome(payload), Operand::Outcome(Ok(value))) => {
                Operand::Outcome(Ok(Box::new(payload.held(*value, whole)?)))
            }
            (Self::Array(_, Some(length)), Operand::Vector(values) | Operand::List(values))
                if values.len() != *length =>
            {
                return None;
            }
            (
                Self::List(element) | Self::Array(element, _),
                Operand::Vector(values) | Operand::List(values),
            ) => Operand::Vector(
                values
                    .into_iter()
                    .map(|value| element.held(value, whole))
                    .collect::<Option<_>>()?,
            ),
            (Self::Tuple(parts), Operand::List(values)) => {
                if parts.len() != values.len() {
                    return None;
                }
                let held = parts.iter().zip(values);
                Operand::List(
                    held.map(|(part, value)| part.held(value, whole))
                        .collect::<Option<_>>()?,
                )
            }
            (_, value) => value,
        })
    }

    /// Values of this type to try an owner on.
    pub(super) fn samples(&self, seeds: &Seeds) -> Vec<Operand> {
        match self {
            // The limits of the type are where `checked_add` and `wrapping_add`
            // part, so they are tried after the numbers the code spells.
            Self::Scalar(Scalar::Int(ty)) => seeds
                .numbers
                .iter()
                .copied()
                .chain(
                    super::readable_range(ty)
                        .into_iter()
                        .flat_map(<[i128; 2]>::from),
                )
                .filter_map(|value| self.hold(integer(value, None)?))
                .collect(),
            Self::Scalar(Scalar::Bool) => vec![Operand::Bool(false), Operand::Bool(true)],
            Self::Float(width) => seeds.floats(*width),
            Self::Text => seeds.texts.iter().cloned().map(Operand::Text).collect(),
            Self::Char => seeds
                .letters()
                .map(|one| Operand::Text(one.into()))
                .collect(),
            Self::Duration => seeds
                .numbers
                .iter()
                .flat_map(|number| super::durations::samples(*number))
                .collect(),
            Self::List(element) => {
                let elements = element.samples(seeds);
                let runs = (1..=3).flat_map(|length| elements.windows(length));
                std::iter::once(Vec::new())
                    .chain(runs.map(<[Operand]>::to_vec))
                    .map(Operand::Vector)
                    .collect()
            }
            Self::Array(element, length) => {
                let elements = element.samples(seeds);
                let lengths = length.map_or(1..=3, |length| length..=length);
                lengths
                    .flat_map(|length| {
                        let turns = elements.iter().cycle().take(elements.len() + length);
                        let turns: Vec<Operand> = turns.cloned().collect();
                        turns
                            .windows(length.max(1))
                            .map(|window| window.iter().take(length).cloned().collect())
                            .map(Operand::Vector)
                            .collect::<Vec<_>>()
                    })
                    .take(64)
                    .collect()
            }
            Self::Tuple(parts) => {
                let choices: Vec<_> = parts.iter().map(|part| part.samples(seeds)).collect();
                combinations(&choices).map(Operand::List).collect()
            }
            Self::Keyed(kind, key, value) => {
                let entry = if kind.is_map() {
                    Self::Tuple(vec![key.as_ref().clone(), value.as_ref().clone()])
                } else {
                    key.as_ref().clone()
                };
                let entries = entry.samples(seeds);
                let runs = (1..=3).flat_map(|length| entries.windows(length));
                std::iter::once([].as_slice())
                    .chain(runs)
                    .filter_map(|entries| kind.of(entries).map(Operand::Keyed))
                    .collect()
            }
            Self::Lock(held) => held.samples(seeds).into_iter().map(locks::closed).collect(),
            Self::Record(shape) => shape.samples(seeds),
            Self::Object(shapes) => shapes
                .iter()
                .flat_map(|shape| shape.samples(seeds))
                .collect(),
            Self::Any => Self::Scalar(Scalar::Int("i32")).samples(seeds),
            Self::Maybe(payload) => {
                let held = payload.samples(seeds).into_iter();
                std::iter::once(Operand::Maybe(None))
                    .chain(held.map(|value| Operand::Maybe(Some(Box::new(value)))))
                    .filter_map(|value| self.hold(value))
                    .collect()
            }
            Self::Outcome(_) | Self::Collection | Self::Other => Vec::new(),
        }
    }

    /// `before`, a place the function writes through, as `after` leaves it.
    pub(super) fn updated(&self, before: Operand, after: Operand) -> Option<Operand> {
        match self {
            Self::Record(shape) => shape.updated(before, after),
            _ => Some(after),
        }
    }

    pub(super) fn default_value(&self) -> Option<Operand> {
        match self {
            Self::Scalar(Scalar::Int(ty)) => integer(0, Some(ty)),
            Self::Scalar(Scalar::Bool) => Some(Operand::Bool(false)),
            Self::Text => Some(Operand::Text(String::new())),
            Self::Duration => super::durations::constant("Duration::ZERO"),
            Self::List(_) => Some(Operand::Vector(Vec::new())),
            Self::Keyed(kind, ..) => kind.of(&[]).map(Operand::Keyed),
            Self::Maybe(_) => Some(Operand::Maybe(None)),
            Self::Lock(held) => held.default_value().map(locks::closed),
            Self::Record(shape) => shape.default_value(),
            Self::Float(width) => Float::literal(0.0, None)?.held(*width).map(Operand::Float),
            Self::Tuple(parts) => parts
                .iter()
                .map(Self::default_value)
                .collect::<Option<_>>()
                .map(Operand::List),
            Self::Array(..)
            | Self::Outcome(_)
            | Self::Char
            | Self::Collection
            | Self::Object(_)
            | Self::Any
            | Self::Other => None,
        }
    }
}

/// A name that a block binds, and what it held around the block.
struct Hidden {
    name: String,
    outer: Option<Operand>,
    /// The lock whose value the name holds.
    guard: Option<Guard>,
}

impl Hidden {
    /// Bind `name` to `value`.
    fn by(name: String, value: Operand, names: &mut BTreeMap<String, Operand>) -> Self {
        let outer = names.insert(name.clone(), value);
        Self {
            name,
            outer,
            guard: None,
        }
    }
}

/// Run a block on the values in `names`, and leave in them what it writes. A
/// name the block binds itself is gone after it.
fn run(
    reading: &Reading<'_>,
    version: Version,
    block: &ast::BlockExpr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<Exit> {
    let mut hidden = Vec::new();
    let exit = run_statements(reading, version, block, names, &mut hidden)
        .or_else(|| reading.exits.left().map(Exit::Returned))?;
    for Hidden { name, outer, guard } in hidden.into_iter().rev() {
        let held = match outer {
            Some(outer) => names.insert(name, outer),
            None => names.remove(&name),
        };
        if let Some(guard) = guard {
            guard.close(held?, names)?;
        }
    }
    Some(exit)
}

fn run_statements(
    reading: &Reading<'_>,
    version: Version,
    block: &ast::BlockExpr,
    names: &mut BTreeMap<String, Operand>,
    hidden: &mut Vec<Hidden>,
) -> Option<Exit> {
    if !runs_in_place(block) {
        return None;
    }
    let statements = block.stmt_list()?;
    for statement in statements.statements() {
        // An item is there before the first statement.
        let ast::Stmt::Item(item) = statement else {
            continue;
        };
        match item {
            ast::Item::Const(item) => {
                let declared = Declared::read(&item.ty()?, &|name| reading.types().named(name));
                let value = reading.eval(&item.body()?, version, Scope::Owner(names), 0)?;
                let name = item.name()?.text().to_string();
                hidden.push(Hidden::by(name, declared.hold(value)?, names));
            }
            ast::Item::Use(import) if imports_std(&import) => {}
            // Read with the body, so long as nothing is written through it.
            ast::Item::Fn(_) => {}
            _ => return None,
        }
    }
    for statement in statements.statements() {
        reading.exits.clear();
        if is_attributed(statement.syntax()) {
            return None;
        }
        match statement {
            ast::Stmt::LetStmt(binding) => {
                let Some(given) = binding.initializer() else {
                    // `let paid;` is filled later, which is a write to no name.
                    return None;
                };
                if matches!(given, ast::Expr::ClosureExpr(_)) {
                    // Read at its calls. It may not hide a value of that name.
                    let ast::Pat::IdentPat(name) = binding.pat()? else {
                        return None;
                    };
                    if names.contains_key(&plain_binding(&name)?) {
                        return None;
                    }
                    continue;
                }
                if let Some((guard, name, value)) = Guard::of(&binding, names) {
                    let mut bound = Hidden::by(name, value, names);
                    bound.guard = Some(guard);
                    hidden.push(bound);
                    continue;
                }
                take_out(reading, version, &given, names);
                let value = reading.eval(&given, version, Scope::Owner(names), 0)?;
                let value = match binding.ty() {
                    Some(ty) => {
                        Declared::read(&ty, &|name| reading.types().named(name)).hold(value)?
                    }
                    None => value,
                };
                let mut bound = Bound::new();
                if !reading.takes(&binding.pat()?, &value, &mut bound)? {
                    // `let Some(n) = .. else { return 0 };`
                    let other = binding.let_else()?.block_expr()?;
                    return match run(reading, version, &other, names)? {
                        exit @ (Exit::Returned(_) | Exit::Broken | Exit::Continued) => Some(exit),
                        Exit::Tail(_) | Exit::Through => None,
                    };
                }
                for (name, value) in bound {
                    hidden.push(Hidden::by(name, value, names));
                }
            }
            ast::Stmt::ExprStmt(statement) => {
                match end(reading, version, &statement.expr()?, names)? {
                    exit @ (Exit::Returned(_) | Exit::Broken | Exit::Continued) => {
                        return Some(exit);
                    }
                    Exit::Tail(_) | Exit::Through => {}
                }
            }
            ast::Stmt::Item(_) => {}
        }
    }
    reading.exits.clear();
    match statements.tail_expr() {
        Some(tail) => end(reading, version, &tail, names),
        None => Some(Exit::Through),
    }
}

/// How one statement or tail expression ends.
fn end(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<Exit> {
    take_out(reading, version, expr, names);
    // `seen.insert(3);`
    if let ast::Expr::MethodCallExpr(call) = expr
        && let Some(value) = reading.exits.taken(call)
    {
        return Some(Exit::Tail(value));
    }
    if let Some(written) = write_entry(reading, version, expr, names) {
        return written.then_some(Exit::Through);
    }
    if let Some(written) = write(reading, version, expr, names) {
        return written.then_some(Exit::Through);
    }
    let eval = |expr: &ast::Expr, names: &BTreeMap<String, Operand>| {
        reading.eval(expr, version, Scope::Owner(names), 0)
    };
    match expr {
        ast::Expr::ReturnExpr(returned) => Some(Exit::Returned(eval(&returned.expr()?, names)?)),
        ast::Expr::BlockExpr(block) => run(reading, version, block, names),
        ast::Expr::IfExpr(branch) => {
            let mut bound = Bound::new();
            take_out(reading, version, &branch.condition()?, names);
            let scope = Scope::Owner(names);
            if reading.holds(&branch.condition()?, version, scope, 0, &mut bound)? {
                let block = ast::Expr::BlockExpr(branch.then_branch()?);
                return end_with(reading, version, &block, names, bound);
            }
            match branch.else_branch() {
                None => Some(Exit::Through),
                Some(ast::ElseBranch::Block(block)) => run(reading, version, &block, names),
                Some(ast::ElseBranch::IfExpr(nested)) => {
                    end(reading, version, &ast::Expr::IfExpr(nested), names)
                }
            }
        }
        ast::Expr::MatchExpr(choice) => {
            take_out(reading, version, &choice.expr()?, names);
            let value = eval(&choice.expr()?, names)?;
            let (chosen, bound) =
                reading.arm_for(choice, &value, version, Scope::Owner(names), 0)?;
            end_with(reading, version, &chosen, names, bound)
        }
        ast::Expr::ForExpr(turns) if turns.label().is_none() => {
            let values = match turns.iterable()? {
                ast::Expr::RangeExpr(range) => numbers_of(
                    &eval(&range.start()?, names)?,
                    &eval(&range.end()?, names)?,
                    &range,
                )?,
                values => match eval(&values, names)? {
                    Operand::Vector(values) => values,
                    Operand::Keyed(entries) => entries.listed()?,
                    _ => return None,
                },
            };
            let block = ast::Expr::BlockExpr(turns.loop_body()?);
            for value in values {
                let mut bound = Bound::new();
                if !reading.takes(&turns.pat()?, &value, &mut bound)? {
                    return None;
                }
                match end_with(reading, version, &block, names, bound)? {
                    exit @ Exit::Returned(_) => return Some(exit),
                    Exit::Broken => break,
                    Exit::Tail(_) | Exit::Through | Exit::Continued => {}
                }
            }
            Some(Exit::Through)
        }
        ast::Expr::WhileExpr(turns) if turns.label().is_none() => {
            for _ in 0..MAX_TURNS {
                let mut bound = Bound::new();
                take_out(reading, version, &turns.condition()?, names);
                let scope = Scope::Owner(names);
                if !reading.holds(&turns.condition()?, version, scope, 0, &mut bound)? {
                    return Some(Exit::Through);
                }
                let block = ast::Expr::BlockExpr(turns.loop_body()?);
                match end_with(reading, version, &block, names, bound)? {
                    exit @ Exit::Returned(_) => return Some(exit),
                    Exit::Broken => return Some(Exit::Through),
                    Exit::Tail(_) | Exit::Through | Exit::Continued => {}
                }
            }
            None
        }
        ast::Expr::LoopExpr(turns) if turns.label().is_none() => {
            let block = ast::Expr::BlockExpr(turns.loop_body()?);
            for _ in 0..MAX_TURNS {
                match end_with(reading, version, &block, names, Bound::new())? {
                    exit @ Exit::Returned(_) => return Some(exit),
                    Exit::Broken => return Some(Exit::Through),
                    Exit::Tail(_) | Exit::Through | Exit::Continued => {}
                }
            }
            None
        }
        ast::Expr::BreakExpr(stop) => {
            (stop.lifetime().is_none() && stop.expr().is_none()).then_some(Exit::Broken)
        }
        ast::Expr::ContinueExpr(next) => next.lifetime().is_none().then_some(Exit::Continued),
        ast::Expr::MacroExpr(invocation) if passes(reading, version, invocation, names) => {
            Some(Exit::Through)
        }
        other => eval(other, names).map(Exit::Tail),
    }
}

/// The numbers of `0..n` or `1..=n`, up to [`MAX_TURNS`] of them.
fn numbers_of(start: &Operand, end: &Operand, range: &ast::RangeExpr) -> Option<Vec<Operand>> {
    let (Operand::Int { value: start, ty }, Operand::Int { value: end, ty: of }) = (start, end)
    else {
        return None;
    };
    let ty = shared_type(*ty, *of)?;
    let end = match range.op_kind()? {
        ast::RangeOp::Exclusive => *end,
        ast::RangeOp::Inclusive => end.checked_add(1)?,
    };
    if end.checked_sub(*start)? > i128::try_from(MAX_TURNS).ok()? {
        return None;
    }
    (*start..end).map(|value| integer(value, ty)).collect()
}

/// How `expr` ends with the names of a pattern in scope. What it writes to
/// another name stays; a write to one of these may reach what the pattern
/// took apart, so it is not read.
fn end_with(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &mut BTreeMap<String, Operand>,
    bound: Bound,
) -> Option<Exit> {
    if bound.is_empty() {
        return end(reading, version, expr, names);
    }
    let mut inner = with(Scope::Owner(names), &bound);
    let given: Vec<Operand> = bound
        .iter()
        .filter_map(|(name, _)| inner.get(name).cloned())
        .collect();
    let exit = end(reading, version, expr, &mut inner)?;
    for ((name, _), given) in bound.into_iter().zip(given) {
        if inner.get(&name) != Some(&given) {
            return None;
        }
        match names.get(&name).cloned() {
            Some(outer) => inner.insert(name, outer),
            None => inner.remove(&name),
        };
    }
    *names = inner;
    Some(exit)
}

/// The value of a block with statements where an expression stands. `None` when
/// it writes to a name around it, or leaves the function.
pub(super) fn block_value(
    reading: &Reading<'_>,
    version: Version,
    block: &ast::BlockExpr,
    names: &BTreeMap<String, Operand>,
) -> Option<Operand> {
    let mut inner = names.clone();
    match run(reading, version, block, &mut inner)? {
        Exit::Tail(value) if inner == *names => Some(value),
        Exit::Returned(value) if inner == *names => reading.exits.leave(value),
        _ => None,
    }
}

/// Whether a macro statement leaves the function running and its names as they
/// were: an `assert!` that holds, or a print of plain names.
fn passes(
    reading: &Reading<'_>,
    version: Version,
    invocation: &ast::MacroExpr,
    names: &BTreeMap<String, Operand>,
) -> bool {
    let holds = || {
        let call = invocation.macro_call()?;
        let path = call.path()?.syntax().text().to_string();
        let tokens = call.token_tree()?.syntax().text().to_string();
        let ast::Expr::ArrayExpr(list) = parse_operand(&bracketed(&tokens)?)? else {
            return None;
        };
        let ast::ArrayExprKind::ElementList(mut arguments) = list.kind() else {
            return None;
        };
        let mut value = || reading.eval(&arguments.next()?, version, Scope::Owner(names), 0);
        match path.as_str() {
            "assert" | "debug_assert" => Some(value()? == Operand::Bool(true)),
            "assert_eq" | "debug_assert_eq" | "assert_ne" | "debug_assert_ne" => {
                let negated = path.ends_with("ne");
                let both = binary_value(BinaryOp::CmpOp(CmpOp::Eq { negated }), value()?, value()?);
                Some(both? == Operand::Bool(true))
            }
            "println" | "eprintln" | "print" | "eprint" => Some(arguments.all(|argument| {
                matches!(argument, ast::Expr::Literal(_) | ast::Expr::PathExpr(_))
            })),
            _ => None,
        }
    };
    holds() == Some(true)
}

/// Whether `import` brings in names of the standard library as they are.
fn imports_std(import: &ast::Use) -> bool {
    let text = import.syntax().text().to_string();
    ["use std::", "use core::"]
        .iter()
        .any(|root| text.starts_with(root))
        && !text.contains('*')
        && !text.split_whitespace().any(|word| word == "as")
}

/// What each type parameter of `function` holds.
fn type_parameters(function: &ast::Fn, types: &Types) -> BTreeMap<String, Declared> {
    let Some(list) = function.generic_param_list() else {
        return BTreeMap::new();
    };
    let wheres: Vec<ast::WherePred> = function
        .where_clause()
        .into_iter()
        .flat_map(|clause| clause.predicates())
        .collect();
    list.generic_params()
        .filter_map(|param| {
            let ast::GenericParam::TypeParam(param) = param else {
                return None;
            };
            let name = param.name()?.text().to_string();
            let wheres = wheres
                .iter()
                .filter(|pred| {
                    pred.ty()
                        .is_some_and(|ty| ty.syntax().text() == name.as_str())
                })
                .filter_map(HasTypeBounds::type_bound_list);
            let declared = bounded(param.type_bound_list().into_iter().chain(wheres), &|name| {
                types.named(name)
            });
            Some((name, declared))
        })
        .collect()
}

/// The length parameters of `function`, each with the first parameter that is
/// an array of that length.
fn lengths(function: &ast::Fn, list: &ast::ParamList) -> Vec<(String, usize)> {
    let Some(generic) = function.generic_param_list() else {
        return Vec::new();
    };
    generic
        .generic_params()
        .filter_map(|param| match param {
            ast::GenericParam::ConstParam(param) => Some(param.name()?.text().to_string()),
            _ => None,
        })
        .filter_map(|name| {
            let position = list.params().position(|param| {
                let mut ty = param.ty();
                if let Some(ast::Type::RefType(reference)) = &ty {
                    ty = reference.ty();
                }
                matches!(ty, Some(ast::Type::ArrayType(array))
                    if array.const_arg().is_some_and(|of| of.syntax().text() == name.as_str()))
            })?;
            Some((name, position))
        })
        .collect()
}

/// The functions `block` declares among its statements. `None` when one of them
/// is not read, since a call may mean it.
fn inner_functions(block: &ast::BlockExpr, types: &Types) -> Option<BTreeMap<String, Rc<Body>>> {
    block
        .stmt_list()?
        .statements()
        .filter_map(|statement| match statement {
            ast::Stmt::Item(ast::Item::Fn(function)) => Some(function),
            _ => None,
        })
        .map(|function| {
            let body = Body::read(&function.syntax().text().to_string(), types)?;
            Some((function.name()?.text().to_string(), Rc::new(body)))
        })
        .collect()
}

/// #20986: run `expr` when it writes: `x = ..`, `self.k += ..`, `*count -= ..`,
/// `v.push(..)`, `v.insert(0, ..)`, `text.push_str(..)` or `v.clear()`. The outer `None` when it is
/// no write, `Some(false)` when it is one that is not read.
fn write(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<bool> {
    let eval = |expr: Option<ast::Expr>, names: &BTreeMap<String, Operand>| {
        reading.eval(&expr?, version, Scope::Owner(names), 0)
    };
    let (place, value) = match expr {
        ast::Expr::BinExpr(assignment) => {
            let BinaryOp::Assignment { op } = assignment.op_kind()? else {
                return None;
            };
            let read = || {
                let place = assignment.lhs()?;
                let given = eval(assignment.rhs(), names)?;
                let held = held_at(&place, names)?.clone();
                let value = match op {
                    Some(op) => binary_value(BinaryOp::ArithOp(op), held.clone(), given)?,
                    None => given,
                };
                Some((place, typed_like(&held, value)?))
            };
            let Some(read) = read() else {
                return Some(false);
            };
            read
        }
        ast::Expr::MethodCallExpr(call) => {
            let method = call.name_ref()?.text().to_string();
            if !matches!(
                method.as_str(),
                "push" | "push_back" | "push_front" | "push_str" | "insert" | "clear"
            ) {
                return super::reordering::rewrite(reading, version, call, &method, names);
            }
            let read = || {
                let place = call.receiver()?;
                let mut arguments = call.arg_list()?.args();
                let argument = arguments.next();
                let value = match (method.as_str(), held_at(&place, names)?.clone(), argument) {
                    ("push_front", Operand::Vector(mut values), Some(value)) => {
                        values.insert(0, eval(Some(value), names)?);
                        Operand::Vector(values)
                    }
                    ("push" | "push_back", Operand::Vector(mut values), Some(value)) => {
                        values.push(eval(Some(value), names)?);
                        Operand::Vector(values)
                    }
                    ("push" | "push_str", Operand::Text(text), Some(value)) => {
                        let Operand::Text(more) = eval(Some(value), names)? else {
                            return None;
                        };
                        Operand::Text(text + &more)
                    }
                    ("insert", Operand::Vector(mut values), Some(at)) => {
                        let Operand::Int { value: at, .. } = eval(Some(at), names)? else {
                            return None;
                        };
                        let given = eval(arguments.next(), names)?;
                        // Past the end it panics.
                        let at = usize::try_from(at).ok().filter(|at| *at <= values.len())?;
                        values.insert(at, given);
                        Operand::Vector(values)
                    }
                    ("clear", Operand::Vector(_), None) => Operand::Vector(Vec::new()),
                    ("clear", Operand::Text(_), None) => Operand::Text(String::new()),
                    _ => return None,
                };
                Some((place, value))
            };
            let Some(read) = read() else {
                return Some(false);
            };
            read
        }
        ast::Expr::CallExpr(call) => return super::reordering::exchange(call, names),
        _ => return None,
    };
    Some(place_in(&place, names).map(|held| *held = value).is_some())
}

/// `value` in a place that holds `held`: a number keeps the place's type.
pub(super) fn typed_like(held: &Operand, value: Operand) -> Option<Operand> {
    match (held, value) {
        (Operand::Int { ty, .. }, Operand::Int { value, ty: given }) => {
            integer(value, shared_type(*ty, given)?)
        }
        (Operand::Int { .. }, _) => None,
        (_, value) => Some(value),
    }
}

/// The names from the outside in of `total`, `*total` or `self.total`.
fn place_names(place: &ast::Expr) -> Option<(String, Vec<String>)> {
    match place {
        ast::Expr::PathExpr(_) => Some((super::plain_name(place)?, Vec::new())),
        ast::Expr::ParenExpr(paren) => place_names(&paren.expr()?),
        ast::Expr::PrefixExpr(prefix) if prefix.op_kind() == Some(ast::UnaryOp::Deref) => {
            place_names(&prefix.expr()?)
        }
        ast::Expr::FieldExpr(field) => {
            let (name, mut fields) = place_names(&field.expr()?)?;
            fields.push(field.name_ref()?.text().to_string());
            Some((name, fields))
        }
        ast::Expr::MethodCallExpr(_) => {
            let (lock, field) = locks::opens(place)?;
            let (name, mut fields) = place_names(&lock)?;
            fields.push(field.to_string());
            Some((name, fields))
        }
        _ => None,
    }
}

pub(super) fn held_at<'a>(
    place: &ast::Expr,
    names: &'a BTreeMap<String, Operand>,
) -> Option<&'a Operand> {
    let (name, fields) = place_names(place)?;
    let mut held = names.get(&name)?;
    for field in &fields {
        let Operand::Record(_, inner) = held else {
            return None;
        };
        held = inner.get(field)?;
    }
    Some(held)
}

pub(super) fn place_in<'a>(
    place: &ast::Expr,
    names: &'a mut BTreeMap<String, Operand>,
) -> Option<&'a mut Operand> {
    let (name, fields) = place_names(place)?;
    let mut held = names.get_mut(&name)?;
    for field in &fields {
        let Operand::Record(_, inner) = held else {
            return None;
        };
        held = inner.get_mut(field)?;
    }
    Some(held)
}

/// The value of an expression only a returned value, or a test of one, spells:
/// `None`, `Error::Empty`, `'a'`, `&"a"`, `vec!["a", "b"]`, `Size { w: 1 }`. The outer `None`
/// when `expr` is not one of these.
pub(super) fn standard_value(
    expr: &ast::Expr,
    eval: &dyn Fn(Option<ast::Expr>) -> Option<Operand>,
) -> Option<Option<Operand>> {
    match expr {
        ast::Expr::RefExpr(reference) if reference.mut_token().is_none() => {
            Some(eval(reference.expr()))
        }
        ast::Expr::PathExpr(path) => {
            let text = path.syntax().text().to_string();
            if text == "None" {
                Some(Some(Operand::Maybe(None)))
            } else if text.contains("::") && !text.contains('<') {
                // A constant or a unit variant: one value wherever it is
                // spelled the same way.
                let settled = limit(&text)
                    .or_else(|| Float::limit(&text).map(Operand::Float))
                    .or_else(|| super::durations::constant(&text))
                    .or_else(|| {
                        super::std_values::ordering(&text).map(|name| Operand::Path(name.into()))
                    });
                Some(Some(settled.unwrap_or(Operand::Path(text))))
            } else {
                None
            }
        }
        ast::Expr::Literal(literal) => match literal.kind() {
            ast::LiteralKind::Char(value) => {
                Some(value.value().ok().map(|value| Operand::Text(value.into())))
            }
            _ => Some(literal_value(literal)),
        },
        // #20934: `Version { major, minor: 4 }`. `..base` takes fields the
        // literal does not spell, and `Self` is a different type in each `impl`.
        ast::Expr::RecordExpr(record) => {
            let name = record.path()?.syntax().text().to_string();
            let list = record.record_expr_field_list()?;
            if name == "Self" || list.dotdot_token().is_some() {
                return Some(None);
            }
            let fields = list
                .fields()
                .map(|field| {
                    let name = field.field_name()?.text().to_string();
                    Some((name, eval(field.expr())?))
                })
                .collect::<Option<BTreeMap<_, _>>>()
                // Text that names a field twice is no version of the owner.
                .filter(|fields| fields.len() == list.fields().count());
            Some(fields.map(|fields| Operand::Record(name, fields)))
        }
        ast::Expr::MacroExpr(invocation) => {
            let call = invocation.macro_call()?;
            if call.path()?.syntax().text() == "format" {
                let arguments = call.token_tree()?.syntax().text().to_string();
                return Some(formatted(&arguments, eval));
            }
            if call.path()?.syntax().text() != "vec" {
                return None;
            }
            let elements =
                parse_operand(&bracketed(&call.token_tree()?.syntax().text().to_string())?)?;
            Some(match eval(Some(elements)) {
                Some(Operand::List(values)) => Some(Operand::Vector(values)),
                _ => None,
            })
        }
        _ => None,
    }
}

/// #21014: the value of `u64::MAX` or `i32::MIN`.
fn limit(path: &str) -> Option<Operand> {
    let (ty, name) = path.split_once("::")?;
    let Scalar::Int(ty) = Scalar::named(ty)? else {
        return None;
    };
    let (low, high) = super::exact_range(Some(ty))?;
    match name {
        "MIN" => integer(low, Some(ty)),
        "MAX" => integer(high, Some(ty)),
        _ => None,
    }
}

/// `Meters(4)` or `Shape::Circle(4)`: a call of a name spelled as a type or a
/// variant builds a value of its arguments.
pub(super) fn tuple_struct(call: &ast::CallExpr, arguments: Vec<Operand>) -> Option<Operand> {
    let ast::Expr::PathExpr(callee) = call.expr()? else {
        return None;
    };
    let path = callee.syntax().text().to_string();
    let name = path.rsplit("::").next()?;
    if arguments.is_empty()
        || path.contains('<')
        || name == "Self"
        || !name.starts_with(|first: char| first.is_ascii_uppercase())
    {
        return None;
    }
    let fields = arguments
        .into_iter()
        .enumerate()
        .map(|(position, value)| (position.to_string(), value))
        .collect();
    Some(Operand::Record(path, fields))
}

/// The sum or the product of integers. A total out of range, on the way or at
/// the end, panics or wraps, so it is not read.
fn total(name: &str, values: &[Operand]) -> Option<Operand> {
    if let Some(Operand::Float(_)) = values.first() {
        return Float::total(name, values);
    }
    // One element with a type gives it to all of them.
    let mut ty = None;
    for element in values {
        let Operand::Int { ty: of, .. } = element else {
            return None;
        };
        ty = shared_type(ty, *of)?;
    }
    let mut value: i128 = if name == "sum" { 0 } else { 1 };
    for element in values {
        let Operand::Int { value: next, .. } = element else {
            return None;
        };
        // Without a type, only values that never shrink the total are certain
        // to stay in range when the total does.
        if ty.is_none() && (*next < 0 || *next == 0 && name == "product") {
            return None;
        }
        value = if name == "sum" {
            value.checked_add(*next)?
        } else {
            value.checked_mul(*next)?
        };
        // #23612: with a type, each total on the way has to fit in it.
        integer(value, ty)?;
    }
    integer(value, ty)
}

/// `(a, b)`, `{a, b}` and `[a, b]` as an array expression.
pub(super) fn bracketed(tokens: &str) -> Option<String> {
    let inner = tokens.trim().get(1..tokens.trim().len().checked_sub(1)?)?;
    Some(format!("[{inner}]"))
}

/// `Ok(a)`, `Err(e)`, `String::new()`, `String::from("a")` and `Vec::new()`.
pub(super) fn standard_constructor(path: &str, arguments: &[Operand]) -> Option<Operand> {
    match (path, arguments) {
        ("Ok", [payload]) => Some(Operand::Outcome(Ok(Box::new(payload.clone())))),
        ("Err", [payload]) => Some(Operand::Outcome(Err(Box::new(payload.clone())))),
        ("String::new", []) => Some(Operand::Text(String::new())),
        ("String::from", [text @ Operand::Text(_)]) => Some(text.clone()),
        ("Vec::new" | "VecDeque::new", []) => Some(Operand::Vector(Vec::new())),
        // A box or a counted pointer is held as the value in it.
        ("Box::new" | "Rc::new" | "Arc::new", [held]) => Some(held.clone()),
        ("Cow::Owned" | "Cow::Borrowed" | "Cow::from", [held @ Operand::Text(_)]) => {
            Some(held.clone())
        }
        _ => locks::constructor(path, arguments).or_else(|| constructor(path, arguments)),
    }
}

/// Whether std gives this method to an iterator and not to a slice or a vector.
pub(super) fn only_iterators_have(method: &str) -> bool {
    matches!(
        method,
        "rev"
            | "skip"
            | "take"
            | "map"
            | "filter"
            | "any"
            | "all"
            | "copied"
            | "cloned"
            | "collect"
            | "count"
            | "sum"
            | "product"
            | "nth"
            | "next"
            | "min"
            | "max"
            | "enumerate"
            | "zip"
            | "chain"
            | "flatten"
            | "step_by"
            | "fold"
            | "reduce"
            | "filter_map"
            | "flat_map"
            | "find"
            | "find_map"
            | "position"
            | "partition"
            | "take_while"
            | "skip_while"
            | "min_by"
            | "max_by"
            | "min_by_key"
            | "max_by_key"
    )
}

/// Whether the call that produced a held vector returns an iterator over it.
/// A binding does not say, so it is not one.
pub(super) fn is_iterator_call(receiver: &ast::Expr) -> bool {
    match receiver {
        ast::Expr::ParenExpr(inner) => inner.expr().is_some_and(|inner| is_iterator_call(&inner)),
        ast::Expr::MethodCallExpr(call) => call.name_ref().is_some_and(|name| {
            matches!(
                name.text(),
                "iter"
                    | "into_iter"
                    | "chars"
                    | "bytes"
                    | "lines"
                    | "split"
                    | "rev"
                    | "skip"
                    | "take"
                    | "map"
                    | "filter"
                    | "copied"
                    | "cloned"
                    | "enumerate"
                    | "zip"
                    | "chain"
                    | "flatten"
                    | "step_by"
                    | "filter_map"
                    | "flat_map"
                    | "take_while"
                    | "skip_while"
                    | "windows"
                    | "chunks"
                    | "chunks_exact"
                    | "char_indices"
                    | "matches"
                    | "split_whitespace"
                    | "split_ascii_whitespace"
                    | "split_inclusive"
                    | "split_terminator"
                    | "splitn"
                    | "rsplitn"
                    | "rsplit"
            )
        }),
        _ => false,
    }
}

/// An inherent method of a string, a vector, an `Option` or a `Result`.
pub(super) fn container_method(
    name: &str,
    receiver: &Operand,
    arguments: &[Operand],
) -> Option<Operand> {
    let count = |of: usize| integer(i128::try_from(of).ok()?, Some("usize"));
    let maybe = |value: Option<&Operand>| Operand::Maybe(value.cloned().map(Box::new));
    if let Operand::Keyed(entries) = receiver {
        return entries.method(name, arguments);
    }
    match (name, receiver, arguments) {
        ("to_string" | "to_owned" | "as_str" | "as_ref" | "into", Operand::Text(_), []) => {
            Some(receiver.clone())
        }
        // Case mapping of other text follows the Unicode tables of the
        // toolchain that runs the test.
        ("to_lowercase" | "to_ascii_lowercase", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(text.to_ascii_lowercase()))
        }
        ("to_uppercase" | "to_ascii_uppercase", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(text.to_ascii_uppercase()))
        }
        ("trim" | "trim_start" | "trim_end", Operand::Text(text), []) if text.is_ascii() => {
            Some(Operand::Text(String::from(match name {
                "trim" => text.trim(),
                "trim_start" => text.trim_start(),
                _ => text.trim_end(),
            })))
        }
        // The rest of `text.chars()`: no vector has this method.
        ("as_str", Operand::Vector(letters), []) => letters
            .iter()
            .map(|letter| match letter {
                Operand::Text(letter) => Some(letter.as_str()),
                _ => None,
            })
            .collect::<Option<String>>()
            .map(Operand::Text),
        ("chars", Operand::Text(text), []) => Some(Operand::Vector(
            text.chars()
                .map(|letter| Operand::Text(letter.into()))
                .collect(),
        )),
        ("contains", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.contains(part.as_str())))
        }
        ("contains", Operand::Vector(values) | Operand::List(values), [sought])
            if values.iter().all(|value| same_kind(value, sought)) =>
        {
            Some(Operand::Bool(values.iter().any(|value| value.same(sought))))
        }
        ("eq_ignore_ascii_case", Operand::Text(text), [Operand::Text(other)]) => {
            Some(Operand::Bool(text.eq_ignore_ascii_case(other)))
        }
        ("starts_with", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.starts_with(part.as_str())))
        }
        ("ends_with", Operand::Text(text), [Operand::Text(part)]) => {
            Some(Operand::Bool(text.ends_with(part.as_str())))
        }
        ("sum" | "product", Operand::Vector(values), []) => total(name, values),
        ("rev", Operand::Vector(values), []) => {
            Some(Operand::Vector(values.iter().rev().cloned().collect()))
        }
        ("skip" | "take", Operand::Vector(values), [Operand::Int { value, .. }]) => {
            let at = usize::try_from(*value).ok()?.min(values.len());
            let (taken, skipped) = values.split_at_checked(at)?;
            let kept = if name == "take" { taken } else { skipped };
            Some(Operand::Vector(kept.to_vec()))
        }
        ("copied" | "cloned", Operand::Maybe(_) | Operand::Empty(_), [])
        | ("copied" | "cloned" | "collect", Operand::Vector(_), []) => Some(receiver.clone()),
        // A tuple has none of these methods, so a list is an array.
        ("len", Operand::Vector(values) | Operand::List(values), [])
        | ("count", Operand::Vector(values), []) => count(values.len()),
        ("is_empty", Operand::Vector(values) | Operand::List(values), []) => {
            Some(Operand::Bool(values.is_empty()))
        }
        (
            "iter" | "into_iter" | "to_vec" | "as_slice",
            Operand::Vector(values) | Operand::List(values),
            [],
        ) => Some(Operand::Vector(values.clone())),
        ("first" | "front", Operand::Vector(values) | Operand::List(values), []) => {
            Some(maybe(values.first()))
        }
        // A negative index does not compile, so it is not read.
        ("get", Operand::List(values), [Operand::Int { value, .. }]) => {
            Some(maybe(values.get(usize::try_from(*value).ok()?)))
        }
        ("last" | "back", Operand::Vector(values) | Operand::List(values), []) => {
            Some(maybe(values.last()))
        }
        ("is_some", Operand::Empty(_), []) => Some(Operand::Bool(false)),
        ("is_none", Operand::Empty(_), []) => Some(Operand::Bool(true)),
        ("unwrap_or_default", Operand::Empty(default), []) => Some(default.as_ref().clone()),
        (
            "unwrap_or_default" | "unwrap_or" | "unwrap_or_else" | "expect",
            Operand::Maybe(Some(value)),
            _,
        )
        | (
            "unwrap_or_default" | "unwrap_or" | "unwrap_or_else" | "expect" | "unwrap",
            Operand::Outcome(Ok(value)),
            _,
        ) => Some(value.as_ref().clone()),
        (
            "unwrap_or" | "unwrap_or_else",
            Operand::Maybe(None) | Operand::Empty(_) | Operand::Outcome(Err(_)),
            [fallback],
        ) => Some(fallback.clone()),
        ("or", Operand::Maybe(Some(_)), [_]) => Some(receiver.clone()),
        ("or", Operand::Maybe(None) | Operand::Empty(_), [other]) => Some(other.clone()),
        ("is_ok", Operand::Outcome(value), []) => Some(Operand::Bool(value.is_ok())),
        ("is_err", Operand::Outcome(value), []) => Some(Operand::Bool(value.is_err())),
        ("ok", Operand::Outcome(value), []) => Some(maybe(value.as_deref().ok())),
        ("unwrap_err", Operand::Outcome(Err(value)), []) => Some(value.as_ref().clone()),
        _ => None,
    }
}

/// Whether both are integers, texts or `bool`s, whose values are compared.
fn same_kind(left: &Operand, right: &Operand) -> bool {
    matches!(
        (left, right),
        (Operand::Int { .. }, Operand::Int { .. })
            | (Operand::Text(_), Operand::Text(_))
            | (Operand::Bool(_), Operand::Bool(_))
    )
}
