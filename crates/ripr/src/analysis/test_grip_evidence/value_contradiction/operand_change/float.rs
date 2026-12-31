//! #20956: `f64` and `f32` values, for an owner that casts its result to one.
//!
//! Only the operations Rust gives one result on every target are read: the
//! basic arithmetic, comparisons, casts and the exact rounding methods. An
//! unsuffixed literal has no type until it meets a typed value, and two such
//! literals are not combined, because an `f32` would round between them.

use super::{Operand, Scalar, exact_range, integer};
use ra_ap_syntax::ast::{ArithOp, BinaryOp, CmpOp, Ordering};

/// A value by its bits as `f64`, with its type once one is known. An `f32` is
/// held as the `f64` of the same value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Float {
    bits: u64,
    ty: Option<Width>,
    /// The math library of the target may round the last digits another way.
    rough: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Width {
    F32,
    F64,
}

impl Width {
    pub(super) fn named(text: &str) -> Option<Self> {
        match text.trim() {
            "f32" => Some(Self::F32),
            "f64" => Some(Self::F64),
            _ => None,
        }
    }

    /// `value` rounded to this type.
    fn round(self, value: f64) -> f64 {
        match self {
            Self::F32 => f64::from(value as f32),
            Self::F64 => value,
        }
    }
}

impl Float {
    fn new(value: f64, ty: Option<Width>) -> Self {
        let value = ty.map_or(value, |ty| ty.round(value));
        Self {
            bits: value.to_bits(),
            ty,
            rough: false,
        }
    }

    pub(super) fn literal(value: f64, suffix: Option<&str>) -> Option<Self> {
        let ty = match suffix {
            Some(suffix) => Some(Width::named(suffix)?),
            None => None,
        };
        Some(Self::new(value, ty))
    }

    fn value(self) -> f64 {
        f64::from_bits(self.bits)
    }

    /// Whether two results are the same value of one type. Rough ones are when
    /// no more than rounding may part them.
    /// `f64::INFINITY`. `NAN` is not here: it equals nothing.
    pub(super) fn limit(path: &str) -> Option<Self> {
        let (ty, name) = path.rsplit_once("::")?;
        let ty = ty.trim_start_matches("std::").trim_start_matches("core::");
        let (value, suffix) = match (ty, name) {
            (_, "INFINITY") => (f64::INFINITY, ty),
            (_, "NEG_INFINITY") => (f64::NEG_INFINITY, ty),
            ("f64", "MAX") => (f64::MAX, ty),
            ("f64", "MIN") => (f64::MIN, ty),
            ("f64", "EPSILON") => (f64::EPSILON, ty),
            ("f32", "MAX") => (f64::from(f32::MAX), ty),
            ("f32", "MIN") => (f64::from(f32::MIN), ty),
            ("f32", "EPSILON") => (f64::from(f32::EPSILON), ty),
            ("f64::consts", "PI") => (std::f64::consts::PI, "f64"),
            ("f64::consts", "TAU") => (std::f64::consts::TAU, "f64"),
            ("f64::consts", "E") => (std::f64::consts::E, "f64"),
            _ => return None,
        };
        Self::literal(value, Some(suffix))
    }

    pub(super) fn same(self, other: Self) -> bool {
        if self.rough || other.rough {
            let (left, right) = (self.value(), other.value());
            return left.to_bits() == right.to_bits()
                || (left - right).abs() <= 1e-6 * left.abs().max(right.abs()).max(1.0);
        }
        match (self.ty, other.ty) {
            (Some(left), Some(right)) => left == right && self.bits == other.bits,
            (left, right) => {
                let ty = left.or(right);
                Self::new(self.value(), ty).bits == Self::new(other.value(), ty).bits
            }
        }
    }

    /// This value where a function declares `ty`.
    pub(super) fn held(self, ty: Width) -> Option<Self> {
        self.ty
            .is_none_or(|given| given == ty)
            .then(|| Self::new(self.value(), Some(ty)).as_rough_as(&[self]))
    }

    pub(super) fn negated(self) -> Self {
        Self::new(-self.value(), self.ty).as_rough_as(&[self])
    }

    pub(super) fn is_rough(self) -> bool {
        self.rough
    }

    /// This value, rough when one it was computed from is.
    fn as_rough_as(self, of: &[Self]) -> Self {
        Self {
            rough: self.rough || of.iter().any(|of| of.rough),
            ..self
        }
    }

    /// What `{}` prints.
    pub(super) fn display(self) -> Option<String> {
        Some(match self.exact_type()? {
            Width::F32 => (self.value() as f32).to_string(),
            Width::F64 => self.value().to_string(),
        })
    }

    fn exact_type(self) -> Option<Width> {
        self.ty.filter(|_| !self.rough)
    }

    /// What `{:.2}` prints, for `digits` of 2.
    pub(super) fn rounded(self, digits: usize) -> Option<String> {
        Some(match self.exact_type()? {
            Width::F32 => format!("{:.digits$}", self.value() as f32),
            Width::F64 => format!("{:.digits$}", self.value()),
        })
    }

    pub(super) fn binary(op: BinaryOp, left: Self, right: Self) -> Option<Operand> {
        let ty = match (left.ty, right.ty) {
            (Some(left), Some(right)) if left != right => return None,
            (left, right) => left.or(right)?,
        };
        let of = [left, right];
        let (left, right) = (ty.round(left.value()), ty.round(right.value()));
        let value = match op {
            BinaryOp::ArithOp(ArithOp::Add) => left + right,
            BinaryOp::ArithOp(ArithOp::Sub) => left - right,
            BinaryOp::ArithOp(ArithOp::Mul) => left * right,
            BinaryOp::ArithOp(ArithOp::Div) => left / right,
            BinaryOp::CmpOp(_) if of.iter().any(|of| of.rough) => return None,
            BinaryOp::CmpOp(op) => {
                return Some(Operand::Bool(compare_partial(op, left, right)));
            }
            _ => return None,
        };
        Some(Operand::Float(Self::new(value, Some(ty)).as_rough_as(&of)))
    }

    /// `value as f64`, and `value as u8` of a float.
    pub(super) fn cast(value: &Operand, to: &str) -> Option<Operand> {
        match (value, Width::named(to), Scalar::named(to)) {
            (Operand::Int { value, .. }, Some(Width::F64), _) => {
                Some(Operand::Float(Self::new(*value as f64, Some(Width::F64))))
            }
            // Straight to `f32`: a stop at `f64` would round twice.
            (Operand::Int { value, .. }, Some(Width::F32), _) => Some(Operand::Float(Self::new(
                f64::from(*value as f32),
                Some(Width::F32),
            ))),
            (Operand::Float(float), Some(to), _) => Some(Operand::Float(
                Self::new(float.value(), Some(to)).as_rough_as(&[*float]),
            )),
            (Operand::Float(float), None, Some(Scalar::Int(to))) if !float.rough => {
                let (low, high) = exact_range(Some(to))?;
                // A float cast keeps to the nearest value the type holds.
                integer((float.value() as i128).clamp(low, high), Some(to))
            }
            _ => None,
        }
    }

    /// A method whose result is exact.
    pub(super) fn method(self, name: &str, arguments: &[Operand]) -> Option<Operand> {
        self.ty?;
        // A last digit may move these to the next whole number.
        if self.rough && matches!(name, "floor" | "ceil" | "round" | "trunc" | "fract") {
            return None;
        }
        let value = self.value();
        let result = match (name, arguments) {
            ("clone", []) => value,
            ("to_string", []) => return self.display().map(Operand::Text),
            ("abs", []) => value.abs(),
            ("floor", []) => value.floor(),
            ("ceil", []) => value.ceil(),
            ("round", []) => value.round(),
            ("trunc", []) => value.trunc(),
            // Std leaves the last digit of a higher power open.
            ("powi", [Operand::Int { value: 2, .. }]) => value * value,
            _ => match self.exact(name, arguments) {
                Some(exact) => exact,
                None => {
                    let rough = Self::new(self.approximate(name, arguments)?, self.ty);
                    return Some(Operand::Float(Self {
                        rough: true,
                        ..rough
                    }));
                }
            },
        };
        let given = arguments.iter().filter_map(|argument| match argument {
            Operand::Float(argument) => Some(*argument),
            _ => None,
        });
        let of: Vec<Self> = given.chain([self]).collect();
        Some(Operand::Float(Self::new(result, self.ty).as_rough_as(&of)))
    }
}

/// The largest whole number up to which every one is held.
const WHOLE: f64 = 9_007_199_254_740_992.0;

impl Float {
    /// Results the platform's math library may not round its own way: a root,
    /// a power of whole numbers that stays whole, and the fixed points.
    fn exact(self, name: &str, arguments: &[Operand]) -> Option<f64> {
        let value = self.value();
        if self.rough && matches!(name, "min" | "max" | "clamp" | "signum") {
            return None;
        }
        let other = || match arguments {
            [Operand::Float(other)] => other.held(self.ty?).map(Self::value),
            _ => None,
        };
        // `0.0`, not `-0.0`, whose sign the function may keep.
        let is_zero = self.bits == 0;
        match (name, arguments.len()) {
            ("sqrt", 0) => Some(value.sqrt()),
            ("fract", 0) => Some(value.fract()),
            ("signum", 0) => Some(value.signum()),
            ("recip", 0) => Some(value.recip()),
            ("exp" | "exp2" | "cos" | "cosh", 0) if is_zero => Some(1.0),
            (
                "sin" | "tan" | "sinh" | "tanh" | "asin" | "atan" | "asinh" | "atanh" | "ln_1p"
                | "exp_m1" | "cbrt" | "to_degrees" | "to_radians",
                0,
            ) if is_zero => Some(0.0),
            ("ln" | "log2" | "log10" | "acosh", 0) if value.to_bits() == 1f64.to_bits() => {
                Some(0.0)
            }
            ("cbrt", 0) if value.to_bits() == 1f64.to_bits() => Some(1.0),
            ("powi", 1) => match arguments {
                [Operand::Int { value: power, .. }] => self.whole_power(*power),
                _ => None,
            },
            ("powf", 1) => {
                let power = other()?;
                if power.fract().to_bits() != 0 || power.abs() > 64.0 {
                    return None;
                }
                self.whole_power(power as i128)
            }
            ("min" | "max", 1) => {
                let other = other()?;
                // Which of `0.0` and `-0.0` is taken is not settled.
                if value.to_bits() != other.to_bits() && value.abs() + other.abs() <= 0.0 {
                    return None;
                }
                Some(if name == "min" {
                    value.min(other)
                } else {
                    value.max(other)
                })
            }
            ("hypot", 1) => {
                let square = self.whole_power(2)? + Self::new(other()?, self.ty).whole_power(2)?;
                let root = square.sqrt();
                (square < WHOLE && root.fract().to_bits() == 0).then_some(root)
            }
            ("clamp", 2) => match arguments {
                [Operand::Float(low), Operand::Float(high)] => {
                    let ty = self.ty?;
                    let (low, high) = (low.held(ty)?.value(), high.held(ty)?.value());
                    (low < high).then(|| value.clamp(low, high))
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// A result std leaves the last digits of open. It says that two versions
    /// part on an input, never that they agree on one.
    fn approximate(self, name: &str, arguments: &[Operand]) -> Option<f64> {
        let value = self.value();
        let result = match (name, arguments) {
            ("sin", []) => value.sin(),
            ("cos", []) => value.cos(),
            ("tan", []) => value.tan(),
            ("asin", []) => value.asin(),
            ("acos", []) => value.acos(),
            ("atan", []) => value.atan(),
            ("sinh", []) => value.sinh(),
            ("cosh", []) => value.cosh(),
            ("tanh", []) => value.tanh(),
            ("exp", []) => value.exp(),
            ("exp2", []) => value.exp2(),
            ("exp_m1", []) => value.exp_m1(),
            ("ln", []) => value.ln(),
            ("ln_1p", []) => value.ln_1p(),
            ("log2", []) => value.log2(),
            ("log10", []) => value.log10(),
            ("cbrt", []) => value.cbrt(),
            ("to_degrees", []) => value.to_degrees(),
            ("to_radians", []) => value.to_radians(),
            ("powi", [Operand::Int { value: power, .. }]) => {
                value.powi(i32::try_from(*power).ok()?)
            }
            ("powf", [Operand::Float(other)]) => value.powf(other.value()),
            ("hypot", [Operand::Float(other)]) => value.hypot(other.value()),
            ("atan2", [Operand::Float(other)]) => value.atan2(other.value()),
            ("log", [Operand::Float(other)]) => value.log(other.value()),
            _ => return None,
        };
        result.is_finite().then_some(result)
    }

    /// `self` to `power`, when every step is a whole number that is held.
    fn whole_power(self, power: i128) -> Option<f64> {
        let limit = match self.ty? {
            Width::F32 => 16_777_216.0,
            Width::F64 => WHOLE,
        };
        let value = self.value();
        if !(0..=64).contains(&power) || value.fract().abs() > 0.0 || !value.is_finite() {
            return None;
        }
        let mut result = 1.0;
        for _ in 0..power {
            result *= value;
            if result.abs() >= limit {
                return None;
            }
        }
        Some(result)
    }

    /// The order of two numbers, the outer `None` of `partial_cmp` for `NaN`.
    pub(super) fn order(self, other: Self) -> Option<std::cmp::Ordering> {
        if self.rough || other.rough {
            return None;
        }
        let ty = self.ty.or(other.ty);
        Self::new(self.value(), ty)
            .value()
            .partial_cmp(&Self::new(other.value(), ty).value())
    }

    /// The sum or the product of a list that is not empty.
    pub(super) fn total(name: &str, values: &[Operand]) -> Option<Operand> {
        let op = if name == "sum" {
            ArithOp::Add
        } else {
            ArithOp::Mul
        };
        let (first, rest) = values.split_first()?;
        rest.iter().try_fold(first.clone(), |held, value| {
            let (Operand::Float(left), Operand::Float(right)) = (held, value) else {
                return None;
            };
            Self::binary(BinaryOp::ArithOp(op), left, *right)
        })
    }

    /// What `{:?}` prints.
    pub(super) fn debug(self) -> Option<String> {
        Some(match self.exact_type()? {
            Width::F32 => format!("{:?}", self.value() as f32),
            Width::F64 => format!("{:?}", self.value()),
        })
    }
}

/// `left op right`, `false` when either is not a number.
fn compare_partial(op: CmpOp, left: f64, right: f64) -> bool {
    match op {
        CmpOp::Ord { ordering, strict } => match (ordering, strict) {
            (Ordering::Less, true) => left < right,
            (Ordering::Less, false) => left <= right,
            (Ordering::Greater, true) => left > right,
            (Ordering::Greater, false) => left >= right,
        },
        CmpOp::Eq { negated } => {
            (left.partial_cmp(&right) == Some(std::cmp::Ordering::Equal)) != negated
        }
    }
}
