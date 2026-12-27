//! What a Julia assertion can notice about a call's result.

use super::syntax::{Call, Ex, Kind};
use super::value::{Carry, Val};
use std::collections::HashMap;

#[derive(Clone, Debug, PartialEq)]
pub(super) enum Oracle {
    /// `==`, `===`, `isequal` or the truth of a Boolean result.
    Exact,
    /// An exact comparison of one element, field or derived value.
    ExactPart,
    /// `≈`/`isapprox`; `loose` when the written tolerance is wide.
    Approx {
        loose: bool,
    },
    /// `isnan`, `isinf`, `ismissing`, `isnothing`.
    ValueClass,
    /// `<`, `>`, `in`, `!=` and disjunctions.
    Relational,
    /// `isfinite`.
    Finite,
    /// `isa`, `typeof`, `eltype`.
    TypeOnly,
    /// `size`, `length`, `axes`.
    Shape,
    Throws(String),
    /// Passed to a helper ripr does not read.
    Opaque,
}

/// Coarse grip of an oracle on the returned value.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) enum Grip {
    Unread,
    Smoke,
    Weak,
    Value,
}

impl Oracle {
    pub(super) fn grip(&self) -> Grip {
        match self {
            Oracle::Exact
            | Oracle::ExactPart
            | Oracle::Approx { loose: false }
            | Oracle::ValueClass
            | Oracle::Throws(_) => Grip::Value,
            Oracle::Approx { loose: true } | Oracle::Relational | Oracle::Shape => Grip::Weak,
            Oracle::Finite | Oracle::TypeOnly => Grip::Smoke,
            Oracle::Opaque => Grip::Unread,
        }
    }

    pub(super) fn describe(&self) -> &'static str {
        match self {
            Oracle::Exact => "checks the exact value",
            Oracle::ExactPart => "checks part of the value exactly",
            Oracle::Approx { loose: false } => "checks the value within a tolerance",
            Oracle::Approx { loose: true } => "checks the value within a wide tolerance",
            Oracle::ValueClass => "checks only the kind of value (such as NaN)",
            Oracle::Relational => "checks only a relation, not the value",
            Oracle::Finite => "checks only that the result is finite",
            Oracle::TypeOnly => "checks only the result's type",
            Oracle::Shape => "checks only the result's shape",
            Oracle::Throws(_) => "checks only that an exception is thrown",
            Oracle::Opaque => "passes the result to a helper ripr does not read",
        }
    }
}

type Seen = HashMap<(usize, usize), Val>;

/// Tolerance at or above this is described as wide.
const LOOSE: f64 = 0.05;

pub(super) fn observe(
    ex: &Ex,
    seen: &Seen,
    options: &[(String, Val)],
    out: &mut Vec<(usize, Oracle)>,
) {
    match &*ex.kind {
        Kind::Binary(op, lhs, rhs) => {
            let op = op.strip_prefix('.').unwrap_or(op);
            match op {
                "==" | "===" | "≡" => equality(lhs, rhs, None, seen, out),
                "≈" => equality(lhs, rhs, Some(loose(options)), seen, out),
                "isa" => side(lhs, seen, &mut |id, _| out.push((id, Oracle::TypeOnly))),
                "&&" | "&" => {
                    observe(lhs, seen, options, out);
                    observe(rhs, seen, options, out);
                }
                "||" | "|" => {
                    let mut inner = Vec::new();
                    observe(lhs, seen, options, &mut inner);
                    observe(rhs, seen, options, &mut inner);
                    out.extend(inner.into_iter().map(|(id, _)| (id, Oracle::Relational)));
                }
                _ => {
                    for part in [lhs, rhs] {
                        side(part, seen, &mut |id, seen| {
                            out.push((id, seen.under(Oracle::Relational)));
                        });
                    }
                }
            }
        }
        Kind::Chain(operands, operators) => {
            let equal = operators.iter().all(|op| op == "==" || op == "===");
            for operand in operands {
                side(operand, seen, &mut |id, view| {
                    let oracle = if equal {
                        Oracle::Exact
                    } else {
                        Oracle::Relational
                    };
                    out.push((id, view.under(oracle)));
                });
            }
        }
        Kind::Unary(op, inner) if op == "!" => observe(inner, seen, options, out),
        Kind::Block(list) => {
            if let Some(last) = list.last() {
                observe(last, seen, options, out);
            }
        }
        Kind::Macro(name, args) if name == "inferred" => {
            if let Some(last) = args.last() {
                observe(last, seen, options, out);
            }
        }
        Kind::Call(call) => call_oracle(ex, call, seen, options, out),
        _ => side(ex, seen, &mut |id, view| {
            out.push((id, view.under(Oracle::Exact)))
        }),
    }
}

fn call_oracle(
    ex: &Ex,
    call: &Call,
    seen: &Seen,
    options: &[(String, Val)],
    out: &mut Vec<(usize, Oracle)>,
) {
    let name = match &*call.callee.kind {
        Kind::Name(name) | Kind::Field(_, name) => name.as_str(),
        _ => "",
    };
    match (name, call.args.as_slice()) {
        ("isequal" | "==" | "===", [lhs, rhs]) => equality(lhs, rhs, None, seen, out),
        ("isapprox", [lhs, rhs]) => {
            let mut given = options.to_vec();
            for (name, value) in &call.keywords {
                if let (Some(name), Some(value)) =
                    (name, seen.get(&(value.span.start, value.span.end)))
                {
                    given.push((name.clone(), value.clone()));
                }
            }
            equality(lhs, rhs, Some(loose(&given)), seen, out);
        }
        ("isa", [value, _]) => side(value, seen, &mut |id, _| out.push((id, Oracle::TypeOnly))),
        ("all" | "any", [only]) => observe(only, seen, options, out),
        ("all", [predicate, value]) => {
            let oracle = predicate.name().map_or(Oracle::Opaque, predicate_oracle);
            side(value, seen, &mut |id, view| {
                out.push((id, view.under(oracle.clone())))
            });
        }
        (_, [value]) if predicate_oracle(name) != Oracle::Opaque => {
            let oracle = predicate_oracle(name);
            side(value, seen, &mut |id, view| {
                out.push((id, view.under(oracle.clone())))
            });
        }
        _ => {
            let own = seen
                .get(&(ex.span.start, ex.span.end))
                .and_then(Val::trace)
                .is_some_and(|(_, carry)| carry == Carry::Whole);
            let oracle = if own { Oracle::Exact } else { Oracle::Opaque };
            side(ex, seen, &mut |id, _| out.push((id, oracle.clone())));
        }
    }
}

fn predicate_oracle(name: &str) -> Oracle {
    match name {
        "isnan" | "isinf" | "ismissing" | "isnothing" | "iszero" | "isone" => Oracle::ValueClass,
        "isfinite" => Oracle::Finite,
        "isempty" => Oracle::Shape,
        _ => Oracle::Opaque,
    }
}

/// How an operand exposes a traced result.
#[derive(Clone, Copy, PartialEq)]
enum View {
    Whole,
    Part,
    Type,
    Shape,
    Class,
    Finite,
    Opaque,
}

impl View {
    fn under(self, oracle: Oracle) -> Oracle {
        match (self, oracle) {
            (View::Type, _) => Oracle::TypeOnly,
            (View::Shape, _) => Oracle::Shape,
            (View::Finite, _) => Oracle::Finite,
            (View::Class, _) => Oracle::ValueClass,
            (View::Opaque, _) => Oracle::Opaque,
            (View::Part, Oracle::Exact) => Oracle::ExactPart,
            (_, oracle) => oracle,
        }
    }
}

fn equality(
    lhs: &Ex,
    rhs: &Ex,
    tolerance: Option<bool>,
    seen: &Seen,
    out: &mut Vec<(usize, Oracle)>,
) {
    let mut left = Vec::new();
    let mut right = Vec::new();
    side(lhs, seen, &mut |id, view| left.push((id, view)));
    side(rhs, seen, &mut |id, view| right.push((id, view)));
    let both = !left.is_empty() && !right.is_empty();
    for (id, view) in left.into_iter().chain(right) {
        let oracle = match tolerance {
            // Two package results compared with each other share any change
            // that affects both.
            _ if both => Oracle::Relational,
            None => Oracle::Exact,
            Some(loose) => Oracle::Approx { loose },
        };
        out.push((id, view.under(oracle)));
    }
}

fn loose(options: &[(String, Val)]) -> bool {
    options.iter().any(|(name, value)| {
        matches!(name.as_str(), "atol" | "rtol")
            && value
                .num()
                .is_none_or(|tolerance| tolerance.float() >= LOOSE)
    })
}

fn side(ex: &Ex, seen: &Seen, found: &mut dyn FnMut(usize, View)) {
    let value = seen.get(&(ex.span.start, ex.span.end));
    match value {
        Some(Val::Traced(id, Carry::Whole, _)) => return found(*id, View::Whole),
        Some(Val::Vector(items) | Val::Tuple(items)) => {
            for item in items {
                if let Some((id, carry)) = item.trace() {
                    found(
                        id,
                        if carry == Carry::Whole {
                            View::Whole
                        } else {
                            View::Part
                        },
                    );
                }
            }
            return;
        }
        _ => {}
    }
    match &*ex.kind {
        Kind::Call(call) => {
            let name = match &*call.callee.kind {
                Kind::Name(name) | Kind::Field(_, name) => name.as_str(),
                _ => "",
            };
            let view = match name {
                "typeof" | "eltype" => View::Type,
                "size" | "length" | "axes" | "ndims" | "isempty" | "precision" | "firstindex"
                | "lastindex" => View::Shape,
                "isnan" | "isinf" | "ismissing" | "isnothing" => View::Class,
                "isfinite" => View::Finite,
                "abs" | "sum" | "maximum" | "minimum" | "first" | "last" | "real" | "imag"
                | "norm" | "sort" | "round" | "exp" | "log" | "sqrt" | "prod" | "extrema"
                | "getindex" | "parent" | "vec" | "reverse" | "string" | "repr" | "Tuple"
                | "keys" | "values" | "only" | "mean" => View::Part,
                _ => View::Opaque,
            };
            for arg in &call.args {
                side(arg, seen, &mut |id, inner| {
                    found(
                        id,
                        if view == View::Part {
                            inner.max_part()
                        } else {
                            view
                        },
                    );
                });
            }
        }
        _ => {
            if let Some(Val::Traced(id, _, _)) = value {
                found(*id, View::Part);
            } else {
                ex.children(&mut |child| {
                    side(child, seen, &mut |id, view| found(id, view.max_part()));
                });
            }
        }
    }
}

impl View {
    fn max_part(self) -> Self {
        if self == View::Whole {
            View::Part
        } else {
            self
        }
    }
}
