//! The values a typed run holds, and the integer arithmetic on them.

use super::super::declared_integer_range;
use super::decimals::{self, FloatType};
use super::{characters, durations, integers, lists, texts};
use ra_ap_syntax::ast::{self, ArithOp, CmpOp};
use std::cmp::Ordering;
use std::rc::Rc;
use std::time::Duration;

/// A primitive integer type, by its spelling. The size of `usize` and `isize`
/// depends on the target, so their values are held to 32 bits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct IntType {
    spelling: &'static str,
    pub(super) low: i128,
    pub(super) high: i128,
}

/// Without the 128-bit types, whose results an `i128` does not hold.
const INTEGER_TYPES: [&str; 10] = [
    "u8", "u16", "u32", "u64", "usize", "i8", "i16", "i32", "i64", "isize",
];

impl IntType {
    pub(super) fn named(name: &str) -> Option<Self> {
        let spelling = INTEGER_TYPES.into_iter().find(|ty| *ty == name)?;
        let (low, high) = declared_integer_range(match spelling {
            "usize" => "u32",
            "isize" => "i32",
            fixed => fixed,
        })?;
        Some(Self {
            spelling,
            low,
            high,
        })
    }

    pub(super) fn holds(self, value: i128) -> bool {
        (self.low..=self.high).contains(&value)
    }

    /// `MIN` and `MAX`, where they do not depend on the target.
    pub(super) fn limits(self) -> Option<(i128, i128)> {
        (!self.pointer_sized()).then_some((self.low, self.high))
    }

    pub(super) fn signed(self) -> bool {
        self.low < 0
    }

    pub(super) fn spelling(self) -> &'static str {
        self.spelling
    }

    pub(super) fn pointer_sized(self) -> bool {
        self.spelling.ends_with("size")
    }

    pub(super) fn is_byte(self) -> bool {
        self.spelling == "u8"
    }

    pub(super) fn bits(self) -> u32 {
        let magnitude = 128 - self.high.leading_zeros();
        magnitude + u32::from(self.signed())
    }

    /// `value as Self`: the low bits, read in this type. A pointer-sized type
    /// answers only where every target agrees.
    pub(super) fn cast(self, value: i128) -> Option<i128> {
        if self.holds(value) {
            return Some(value);
        }
        let bits = self.bits();
        if self.pointer_sized() {
            return None;
        }
        let modulus = 1i128 << bits;
        let low_bits = value.rem_euclid(modulus);
        Some(if low_bits > self.high {
            low_bits - modulus
        } else {
            low_bits
        })
    }
}

/// The integer types a value linked to no declared type can have: `i32`, and
/// those the read texts spell.
#[derive(Clone, Copy, Debug)]
pub(super) struct Unlinked {
    signed_low: i128,
    high: i128,
    /// A decimal number of no known type is an `f64`.
    pub(super) only_doubles: bool,
}

impl Unlinked {
    pub(super) fn over(texts: &[&str]) -> Self {
        let mut unlinked = Self {
            signed_low: i128::from(i32::MIN),
            high: i128::from(i32::MAX),
            only_doubles: !texts.iter().any(|text| text.contains("f32")),
        };
        for ty in INTEGER_TYPES {
            if let Some(ty) = IntType::named(ty)
                && texts.iter().any(|text| text.contains(ty.spelling))
            {
                unlinked.high = unlinked.high.min(ty.high);
                if ty.signed() {
                    unlinked.signed_low = unlinked.signed_low.max(ty.low);
                }
            }
        }
        unlinked
    }

    /// `value` when each of the types holds it. Below zero that needs a value
    /// already known to be signed: `1 - 2` overflows an unsigned type.
    fn fit(self, value: i128, signed: bool) -> Option<i128> {
        let low = if signed { self.signed_low } else { 0 };
        (low..=self.high).contains(&value).then_some(value)
    }
}

/// What the read source says of a record type.
#[derive(Debug, PartialEq, Eq)]
pub(super) struct Shape {
    /// `Kind::Variant` for a variant.
    pub(super) name: String,
    /// The enum that a variant belongs to.
    pub(super) variant_of: Option<String>,
    /// Its `==` compares field by field.
    pub(super) derives_eq: bool,
    /// Its `clone()` copies field by field.
    pub(super) derives_clone: bool,
    /// What `as` makes of a variant, where no variant holds anything.
    pub(super) number: Option<i128>,
}

impl Shape {
    /// The name of the type.
    pub(super) fn ty(&self) -> &str {
        self.variant_of.as_deref().unwrap_or(&self.name)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Data {
    /// An integer, with its type where a declaration or a suffix gave one.
    Int(i128, Option<IntType>),
    /// A decimal number, with its type where one is known.
    Float(f64, Option<FloatType>),
    Bool(bool),
    Text(String),
    Char(char),
    Unit,
    Record(Rc<Shape>, Vec<(String, Data)>),
    Tuple(Vec<Data>),
    Array(Vec<Data>),
    /// What `collect()` gathered, until a declared type says into what.
    Gathered(Vec<Data>),
    Duration(Duration),
    /// What `parse()` says is wrong with a text.
    Refusal(String),
    /// `Some(..)`, `None`, `Ok(..)`, `Err(..)`, or an `Ordering`.
    Variant(&'static str, Option<Box<Data>>),
}

/// The name of a prelude variant.
pub(super) fn prelude_variant(name: &str) -> Option<&'static str> {
    ["Some", "None", "Ok", "Err"]
        .into_iter()
        .find(|variant| *variant == name)
}

impl Data {
    pub(super) fn truth(&self) -> Option<bool> {
        match self {
            Data::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub(super) fn index(&self) -> Option<usize> {
        match self {
            Data::Int(value, _) => usize::try_from(*value).ok(),
            _ => None,
        }
    }

    /// The part `.field` names.
    pub(super) fn field_mut(&mut self, field: &str) -> Option<&mut Data> {
        match self {
            Data::Record(_, fields) => fields
                .iter_mut()
                .find(|(name, _)| name == field)
                .map(|(_, value)| value),
            Data::Tuple(parts) => parts.get_mut(field.parse::<usize>().ok()?),
            _ => None,
        }
    }

    /// `self == other`, when `==` on these types is known to compare parts.
    pub(super) fn equals(&self, other: &Data) -> Option<bool> {
        self.compared(other, true)
    }

    /// Whether both hold the same parts, whatever their `==` does.
    pub(super) fn same(&self, other: &Data) -> bool {
        self.compared(other, false) == Some(true)
    }

    fn compared(&self, other: &Data, by_operator: bool) -> Option<bool> {
        let all = |left: &[Data], right: &[Data]| {
            if left.len() != right.len() {
                return Some(false);
            }
            let mut equal = true;
            for (left, right) in left.iter().zip(right) {
                equal &= left.compared(right, by_operator)?;
            }
            Some(equal)
        };
        match (self, other) {
            (Data::Int(left, _), Data::Int(right, _)) => {
                self.shared_type(other)?;
                Some(left == right)
            }
            (Data::Float(left, ty), Data::Float(right, other)) => {
                decimals::compared((*left, *ty), (*right, *other), by_operator)
            }
            (Data::Refusal(left), Data::Refusal(right)) => Some(left == right),
            (Data::Duration(left), Data::Duration(right)) => Some(left == right),
            (Data::Bool(left), Data::Bool(right)) => Some(left == right),
            (Data::Text(left), Data::Text(right)) => Some(left == right),
            (Data::Char(left), Data::Char(right)) => Some(left == right),
            (Data::Unit, Data::Unit) => Some(true),
            (Data::Tuple(left), Data::Tuple(right)) | (Data::Array(left), Data::Array(right)) => {
                all(left, right)
            }
            (Data::Variant(left, inner), Data::Variant(right, other)) => {
                match (left == right, inner, other) {
                    (true, Some(inner), Some(other)) => inner.compared(other, by_operator),
                    (same, ..) => Some(same),
                }
            }
            (Data::Record(shape, fields), Data::Record(other, others)) => {
                let by_part = shape.derives_eq || !by_operator;
                if by_part && shape.name != other.name && shape.ty() == other.ty() {
                    return Some(false);
                }
                if shape != other || !by_part || fields.len() != others.len() {
                    return None;
                }
                let mut equal = true;
                for (name, value) in fields {
                    let (_, other) = others.iter().find(|(other, _)| other == name)?;
                    equal &= value.compared(other, by_operator)?;
                }
                Some(equal)
            }
            _ => None,
        }
    }

    /// The integer type both operands have; `Some(None)` when neither has a
    /// known one. `None` for two types, which means a name was misread.
    fn shared_type(&self, other: &Data) -> Option<Option<IntType>> {
        match (self, other) {
            (Data::Int(_, Some(left)), Data::Int(_, Some(right))) => {
                (left == right).then_some(Some(*left))
            }
            // A literal past its type wraps under `allow(overflowing_literals)`.
            (Data::Int(_, ty), Data::Int(free, None))
            | (Data::Int(free, None), Data::Int(_, ty)) => {
                ty.is_none_or(|ty| ty.holds(*free)).then_some(*ty)
            }
            _ => None,
        }
    }
}

/// `value` in the type its operands have, or in every type it can have.
pub(super) fn fitting(
    value: i128,
    ty: Option<IntType>,
    unlinked: Unlinked,
    signed: bool,
) -> Option<Data> {
    match ty {
        Some(ty) => ty.holds(value).then_some(Data::Int(value, Some(ty))),
        None => Some(Data::Int(unlinked.fit(value, signed)?, None)),
    }
}

pub(super) fn negate(value: &Data, unlinked: Unlinked) -> Option<Data> {
    if let Data::Float(value, ty) = value {
        return Some(Data::Float(-value, *ty));
    }
    let Data::Int(value, ty) = value else {
        return None;
    };
    if ty.is_some_and(|ty| !ty.signed()) {
        return None;
    }
    fitting(value.checked_neg()?, *ty, unlinked, true)
}

pub(super) fn not(value: &Data) -> Option<Data> {
    match value {
        Data::Bool(value) => Some(Data::Bool(!value)),
        // The bits of a value whose type is unknown are not known.
        Data::Int(value, Some(ty)) if !ty.pointer_sized() => {
            Some(Data::Int(ty.cast(!value)?, Some(*ty)))
        }
        _ => None,
    }
}

pub(super) fn arithmetic(
    op: ArithOp,
    left: &Data,
    right: &Data,
    unlinked: Unlinked,
) -> Option<Data> {
    let (left_value, right_value) = match (left, right) {
        (Data::Int(left, _), Data::Int(right, _)) => (*left, *right),
        (Data::Float(left, ty), Data::Float(right, other)) => {
            return decimals::arithmetic(op, (*left, *ty), (*right, *other), unlinked);
        }
        (Data::Duration(left), right) => return durations::arithmetic(op, *left, right),
        (Data::Text(left), Data::Text(right)) if op == ArithOp::Add => {
            return texts::joined(left, right);
        }
        (Data::Bool(left), Data::Bool(right)) => {
            return Some(Data::Bool(match op {
                ArithOp::BitAnd => left & right,
                ArithOp::BitOr => left | right,
                ArithOp::BitXor => left ^ right,
                _ => return None,
            }));
        }
        _ => return None,
    };
    if matches!(op, ArithOp::Shl | ArithOp::Shr) {
        return shift(op, left, right_value, unlinked);
    }
    let ty = left.shared_type(right)?;
    let value = match op {
        ArithOp::Add => left_value.checked_add(right_value)?,
        ArithOp::Sub => left_value.checked_sub(right_value)?,
        ArithOp::Mul => left_value.checked_mul(right_value)?,
        ArithOp::Div => left_value.checked_div(right_value)?,
        ArithOp::Rem => {
            // The least signed value by -1 panics here as it does for `/`.
            arithmetic(ArithOp::Div, left, right, unlinked)?;
            left_value.checked_rem(right_value)?
        }
        ArithOp::BitAnd => left_value & right_value,
        ArithOp::BitOr => left_value | right_value,
        ArithOp::BitXor => left_value ^ right_value,
        ArithOp::Shl | ArithOp::Shr => return None,
    };
    fitting(value, ty, unlinked, left_value < 0 || right_value < 0)
}

/// The amount of a shift has a type of its own; the bits a left shift pushes
/// out are dropped without a panic.
fn shift(op: ArithOp, left: &Data, amount: i128, unlinked: Unlinked) -> Option<Data> {
    let Data::Int(value, ty) = left else {
        return None;
    };
    // Eight bits is the narrowest type a value of unknown type can have.
    let bits = ty.map_or(8, IntType::bits);
    let amount = u32::try_from(amount).ok().filter(|amount| *amount < bits)?;
    if op == ArithOp::Shr {
        return Some(Data::Int(value >> amount, *ty));
    }
    let shifted = value
        .checked_mul(1i128.checked_shl(amount)?)
        .filter(|_| amount < 126)?;
    match ty {
        Some(ty) => Some(Data::Int(ty.cast(shifted)?, Some(*ty))),
        None => fitting(shifted, None, unlinked, *value < 0),
    }
}

pub(super) fn compare(op: CmpOp, left: &Data, right: &Data) -> Option<bool> {
    if let CmpOp::Eq { negated } = op {
        return Some(left.equals(right)? != negated);
    }
    // Nothing is less or greater than what is no number.
    let Some(ordering) = order(left, right)? else {
        return Some(false);
    };
    Some(match op {
        CmpOp::Eq { .. } => return None,
        CmpOp::Ord {
            ordering: ast::Ordering::Less,
            strict,
        } => ordering.is_lt() || !strict && ordering.is_eq(),
        CmpOp::Ord {
            ordering: ast::Ordering::Greater,
            strict,
        } => ordering.is_gt() || !strict && ordering.is_eq(),
    })
}

/// How `left` stands to `right`; `Some(None)` beside what is no number.
pub(super) fn order(left: &Data, right: &Data) -> Option<Option<Ordering>> {
    Some(Some(match (left, right) {
        (Data::Int(left_value, _), Data::Int(right_value, _)) => {
            left.shared_type(right)?;
            left_value.cmp(right_value)
        }
        (Data::Float(left, ty), Data::Float(right, other)) => {
            return decimals::ordering((*left, *ty), (*right, *other));
        }
        (Data::Bool(left), Data::Bool(right)) => left.cmp(right),
        (Data::Text(left), Data::Text(right)) => left.cmp(right),
        (Data::Char(left), Data::Char(right)) => left.cmp(right),
        (Data::Duration(left), Data::Duration(right)) => left.cmp(right),
        // The first part that is not equal decides, then the length.
        (Data::Tuple(left), Data::Tuple(right)) | (Data::Array(left), Data::Array(right)) => {
            for (left, right) in left.iter().zip(right) {
                match order(left, right)? {
                    Some(Ordering::Equal) => {}
                    decided => return Some(decided),
                }
            }
            left.len().cmp(&right.len())
        }
        _ => return None,
    }))
}

/// The `Ordering` that a comparison gave.
pub(super) fn ordered(found: &Data) -> Option<Ordering> {
    match found {
        Data::Variant("Less", _) => Some(Ordering::Less),
        Data::Variant("Equal", _) => Some(Ordering::Equal),
        Data::Variant("Greater", _) => Some(Ordering::Greater),
        _ => None,
    }
}

/// A `std::cmp::Ordering`.
pub(super) fn ordering(found: Ordering) -> Data {
    let variant = match found {
        Ordering::Less => "Less",
        Ordering::Equal => "Equal",
        Ordering::Greater => "Greater",
    };
    Data::Variant(variant, None)
}

/// `value as ty`, between integers.
pub(super) fn cast(value: &Data, ty: IntType) -> Option<Data> {
    let cast = match value {
        Data::Int(value, Some(_)) => ty.cast(*value)?,
        // `300 as u8` would first need the type of `300`.
        Data::Int(value, None) => ty.holds(*value).then_some(*value)?,
        Data::Bool(value) => i128::from(*value),
        Data::Record(shape, _) => ty.cast(shape.number?)?,
        _ => return None,
    };
    Some(Data::Int(cast, Some(ty)))
}

/// `ty::from(value)`: the conversions that keep every value.
pub(super) fn convert(value: &Data, ty: IntType) -> Option<Data> {
    match value {
        Data::Int(_, Some(from)) if from.pointer_sized() || ty.pointer_sized() => {
            (*from == ty).then(|| value.clone())
        }
        Data::Int(value, Some(from)) => {
            (ty.holds(from.low) && ty.holds(from.high)).then_some(Data::Int(*value, Some(ty)))
        }
        _ => cast(value, ty),
    }
}

/// A method of the standard library on a value of one of these types. An
/// integer method needs its type, whose limits most of them answer by.
pub(super) fn method(name: &str, value: &Data, arguments: &[Data]) -> Option<Data> {
    match (value, arguments) {
        (_, [other]) if name == "cmp" => Some(ordering(order(value, other)??)),
        (_, [other]) if name == "partial_cmp" => Some(optional(order(value, other)?.map(ordering))),
        (_, []) if name == "clone" => value.clones_by_part().then(|| value.clone()),
        (Data::Text(text), _) => texts::method(name, text, arguments),
        (Data::Char(character), _) => characters::method(name, *character, arguments),
        (Data::Float(value, Some(ty)), _) => decimals::method(name, *value, *ty, arguments),
        (Data::Int(value, _), []) if name == "to_string" => Some(Data::Text(value.to_string())),
        (Data::Bool(value), []) if name == "to_string" => Some(Data::Text(value.to_string())),
        (Data::Array(parts), _) => lists::method(name, parts, arguments),
        (Data::Bool(holds), [value]) if name == "then_some" => {
            Some(optional(holds.then(|| value.clone())))
        }
        (Data::Variant(variant, payload), _) => variant_method(name, variant, payload, arguments),
        (Data::Int(value, Some(ty)), _) => (integer_method(name, *value, *ty, arguments))
            .or_else(|| integers::method(name, *value, *ty, arguments))
            .or_else(|| characters::byte_method(name, *value, *ty, arguments)),
        // `Ord` chooses alike whatever type the literals have.
        (Data::Int(value, None), [Data::Int(other, ty)]) if name == "min" => {
            Some(Data::Int(*value.min(other), *ty))
        }
        (Data::Int(value, None), [Data::Int(other, ty)]) if name == "max" => {
            Some(Data::Int(*value.max(other), *ty))
        }
        (Data::Duration(value), _) => durations::method(name, *value, arguments),
        _ => None,
    }
}

pub(super) fn length(length: usize) -> Option<Data> {
    let length = i128::try_from(length).ok()?;
    Some(Data::Int(length, IntType::named("usize")))
}

impl Data {
    /// Whether nothing inside waits for the type that `collect` gives.
    pub(super) fn settled(&self) -> bool {
        match self {
            Data::Gathered(_) => false,
            Data::Record(_, fields) => fields.iter().all(|(_, value)| value.settled()),
            Data::Tuple(parts) | Data::Array(parts) => parts.iter().all(Data::settled),
            Data::Variant(_, Some(payload)) => payload.settled(),
            _ => true,
        }
    }

    /// Written to a place, which keeps the type that the value `held` there had.
    pub(super) fn in_place_of(self, held: &Data) -> Data {
        match (held, self) {
            (Data::Int(_, Some(ty)), Data::Int(value, None)) if ty.holds(value) => {
                Data::Int(value, Some(*ty))
            }
            (_, value) => value,
        }
    }

    /// Whether no record inside has a `clone` of its own.
    pub(super) fn clones_by_part(&self) -> bool {
        match self {
            Data::Record(shape, fields) => {
                shape.derives_clone && fields.iter().all(|(_, value)| value.clones_by_part())
            }
            Data::Tuple(parts) | Data::Array(parts) => parts.iter().all(Data::clones_by_part),
            Data::Variant(_, Some(payload)) => payload.clones_by_part(),
            _ => true,
        }
    }
}

/// `Some(value)` or `None`.
pub(super) fn optional(value: Option<Data>) -> Data {
    match value {
        Some(value) => Data::Variant("Some", Some(Box::new(value))),
        None => Data::Variant("None", None),
    }
}

fn variant_method(
    name: &str,
    variant: &'static str,
    payload: &Option<Box<Data>>,
    arguments: &[Data],
) -> Option<Data> {
    let payload = payload.as_deref().cloned();
    let holds = matches!(variant, "Some" | "Ok");
    let whole = || Data::Variant(variant, payload.clone().map(Box::new));
    match (name, arguments) {
        ("reverse", []) => Some(match variant {
            "Less" => ordering(Ordering::Greater),
            "Greater" => ordering(Ordering::Less),
            "Equal" => whole(),
            _ => return None,
        }),
        ("then", [other]) if variant == "Equal" => Some(other.clone()),
        ("then", [_]) if matches!(variant, "Less" | "Greater") => Some(whole()),
        ("is_lt" | "is_le" | "is_gt" | "is_ge" | "is_eq" | "is_ne", []) => {
            let order = ordered(&whole())?;
            Some(Data::Bool(match name {
                "is_lt" => order.is_lt(),
                "is_le" => order.is_le(),
                "is_gt" => order.is_gt(),
                "is_ge" => order.is_ge(),
                "is_eq" => order.is_eq(),
                _ => order.is_ne(),
            }))
        }
        ("copied" | "as_ref" | "as_deref", []) => Some(whole()),
        ("cloned", []) => whole().clones_by_part().then(whole),
        ("unwrap" | "unwrap_or_default", []) | ("expect", [_]) if holds => payload,
        ("unwrap_err", []) | ("expect_err", [_]) if variant == "Err" => payload,
        ("unwrap_or", [other]) => {
            if holds {
                payload
            } else {
                Some(other.clone())
            }
        }
        ("or", [_]) if holds => Some(whole()),
        ("or", [other]) if matches!(variant, "None" | "Err") => Some(other.clone()),
        ("is_ok", []) if matches!(variant, "Ok" | "Err") => Some(Data::Bool(holds)),
        ("is_err", []) if matches!(variant, "Ok" | "Err") => Some(Data::Bool(!holds)),
        ("is_some", []) if matches!(variant, "Some" | "None") => Some(Data::Bool(holds)),
        ("is_none", []) if matches!(variant, "Some" | "None") => Some(Data::Bool(!holds)),
        ("ok", []) if matches!(variant, "Ok" | "Err") => Some(optional(payload.filter(|_| holds))),
        ("err", []) if matches!(variant, "Ok" | "Err") => {
            Some(optional(payload.filter(|_| !holds)))
        }
        _ => None,
    }
}

fn integer_method(name: &str, value: i128, ty: IntType, arguments: &[Data]) -> Option<Data> {
    let arguments = arguments
        .iter()
        .map(|argument| match argument {
            Data::Int(argument, other) if other.is_none_or(|other| other == ty) => Some(*argument),
            // `pow` takes its exponent as `u32`.
            Data::Int(argument, _) if name == "pow" => Some(*argument),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    let exact = |value: i128| ty.holds(value).then_some(Data::Int(value, Some(ty)));
    let binary = |operation: &str, other: i128| match operation {
        "add" => value.checked_add(other),
        "sub" => value.checked_sub(other),
        "mul" => value.checked_mul(other),
        _ => None,
    };
    match arguments.as_slice() {
        [] => match name {
            "abs" if ty.signed() => exact(value.checked_abs()?),
            // The least `isize` depends on the target.
            "checked_abs" if ty.signed() && !ty.pointer_sized() => {
                Some(optional(exact(value.checked_abs()?)))
            }
            "checked_neg" if !ty.pointer_sized() => Some(optional(exact(value.checked_neg()?))),
            _ => None,
        },
        [other] => {
            // The limits of `usize` depend on the target.
            let limited = |found: i128| {
                (!ty.pointer_sized() || ty.holds(found) || !ty.signed() && found < 0)
                    .then_some(found)
            };
            if let Some(operation) = name.strip_prefix("saturating_") {
                let found = limited(binary(operation, *other)?)?;
                return exact(found.clamp(ty.low, ty.high));
            }
            if let Some(operation) = name.strip_prefix("wrapping_") {
                return exact(ty.cast(binary(operation, *other)?)?);
            }
            if let Some(operation) = name.strip_prefix("checked_") {
                let found = match operation {
                    "div" => value.checked_div(*other),
                    "rem" => (value.checked_div(*other).and_then(exact))
                        .and_then(|_| value.checked_rem(*other)),
                    _ => Some(limited(binary(operation, *other)?)?),
                };
                return Some(optional(found.and_then(exact)));
            }
            match name {
                "min" => exact(value.min(*other)),
                "max" => exact(value.max(*other)),
                "pow" => exact(value.checked_pow(u32::try_from(*other).ok()?)?),
                _ => None,
            }
        }
        [low, high] if name == "clamp" && low <= high => exact(value.clamp(*low, *high)),
        _ => None,
    }
}
