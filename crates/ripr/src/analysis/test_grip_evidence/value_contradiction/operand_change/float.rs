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

    /// Whether two results are the same value of one type.
    pub(super) fn same(self, other: Self) -> bool {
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
            .then(|| Self::new(self.value(), Some(ty)))
    }

    pub(super) fn negated(self) -> Self {
        Self::new(-self.value(), self.ty)
    }

    /// What `{}` prints.
    pub(super) fn display(self) -> Option<String> {
        Some(match self.ty? {
            Width::F32 => (self.value() as f32).to_string(),
            Width::F64 => self.value().to_string(),
        })
    }

    /// What `{:.2}` prints, for `digits` of 2.
    pub(super) fn rounded(self, digits: usize) -> Option<String> {
        Some(match self.ty? {
            Width::F32 => format!("{:.digits$}", self.value() as f32),
            Width::F64 => format!("{:.digits$}", self.value()),
        })
    }

    pub(super) fn binary(op: BinaryOp, left: Self, right: Self) -> Option<Operand> {
        let ty = match (left.ty, right.ty) {
            (Some(left), Some(right)) if left != right => return None,
            (left, right) => left.or(right)?,
        };
        let (left, right) = (ty.round(left.value()), ty.round(right.value()));
        let value = match op {
            BinaryOp::ArithOp(ArithOp::Add) => left + right,
            BinaryOp::ArithOp(ArithOp::Sub) => left - right,
            BinaryOp::ArithOp(ArithOp::Mul) => left * right,
            BinaryOp::ArithOp(ArithOp::Div) => left / right,
            BinaryOp::CmpOp(op) => {
                return Some(Operand::Bool(compare_partial(op, left, right)));
            }
            _ => return None,
        };
        Some(Operand::Float(Self::new(value, Some(ty))))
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
            (Operand::Float(float), Some(to), _) => {
                Some(Operand::Float(Self::new(float.value(), Some(to))))
            }
            (Operand::Float(float), None, Some(Scalar::Int(to))) => {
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
            _ => return None,
        };
        Some(Operand::Float(Self::new(result, self.ty)))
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
