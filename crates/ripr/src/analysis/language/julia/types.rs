//! Conservative Julia type facts and method selection.
//!
//! Every question answers yes, no or unknown. A call selects a method only
//! when no other method in the package could be chosen instead.

use super::index::{Method, SourceIndex};
use super::syntax::{Ex, Kind};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Tri {
    Yes,
    No,
    Unknown,
}

impl Tri {
    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Tri::No, _) | (_, Tri::No) => Tri::No,
            (Tri::Yes, Tri::Yes) => Tri::Yes,
            _ => Tri::Unknown,
        }
    }
}

/// A type by name. `?` stands for a parameter that is not known.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Ty {
    pub(super) name: String,
    pub(super) params: Vec<Ty>,
}

impl Ty {
    pub(super) fn of(name: &str) -> Self {
        Self {
            name: canonical(name).to_string(),
            params: Vec::new(),
        }
    }

    pub(super) fn array(element: Option<Ty>, rank: usize) -> Self {
        Self {
            name: "Array".to_string(),
            params: vec![
                element.unwrap_or_else(|| Ty::of("?")),
                Ty::of(&rank.to_string()),
            ],
        }
    }

    pub(super) fn show(&self) -> String {
        let params: Vec<String> = self.params.iter().map(Ty::show).collect();
        match (self.name.as_str(), params.as_slice()) {
            ("Array", [element, rank]) if rank == "1" => format!("Vector{{{element}}}"),
            ("Array", [element, rank]) if rank == "2" => format!("Matrix{{{element}}}"),
            (_, []) => self.name.clone(),
            _ => format!("{}{{{}}}", self.name, params.join(", ")),
        }
    }

    fn known(&self) -> bool {
        self.name != "?" && self.params.iter().all(Ty::known)
    }
}

fn canonical(name: &str) -> &str {
    match name {
        "Int" => "Int64",
        "UInt" => "UInt64",
        "Cdouble" => "Float64",
        "Cint" => "Int32",
        other => other,
    }
}

fn builtin_parent(name: &str) -> Option<&'static str> {
    Some(match name {
        "Int8" | "Int16" | "Int32" | "Int64" | "Int128" | "BigInt" => "Signed",
        "UInt8" | "UInt16" | "UInt32" | "UInt64" | "UInt128" => "Unsigned",
        "Signed" | "Unsigned" | "Bool" => "Integer",
        "Float16" | "Float32" | "Float64" | "BigFloat" => "AbstractFloat",
        "Irrational" => "AbstractIrrational",
        "Integer" | "AbstractFloat" | "Rational" | "AbstractIrrational" => "Real",
        "Real" | "Complex" => "Number",
        "String" | "SubString" => "AbstractString",
        "Char" => "AbstractChar",
        "Array" => "DenseArray",
        "DenseArray" | "BitArray" | "SubArray" | "OrdinalRange" | "AbstractRange" => match name {
            "DenseArray" | "BitArray" | "SubArray" | "AbstractRange" => "AbstractArray",
            _ => "AbstractRange",
        },
        "UnitRange" => "AbstractUnitRange",
        "AbstractUnitRange" | "StepRange" => "OrdinalRange",
        "StepRangeLen" | "LinRange" => "AbstractRange",
        "Dict" | "IdDict" => "AbstractDict",
        "Set" | "BitSet" => "AbstractSet",
        "NamedTuple" | "Tuple" | "Symbol" | "Nothing" | "Missing" | "Function" | "Type"
        | "Number" | "AbstractString" | "AbstractChar" | "AbstractArray" | "AbstractDict"
        | "AbstractSet" | "Pair" | "Regex" | "Val" | "IO" | "Module" | "Expr" => "Any",
        "DataType" | "UnionAll" => "Type",
        _ => return None,
    })
}

pub(super) struct Bindings<'a> {
    wheres: &'a [(String, Option<Ex>)],
    bound: BTreeMap<String, Ty>,
}

impl SourceIndex {
    fn parent(&self, name: &str) -> Option<String> {
        if let Some(parent) = self.types.get(name) {
            return match parent {
                None => Some("Any".to_string()),
                Some(parent) => base_name(parent),
            };
        }
        builtin_parent(name).map(str::to_string)
    }

    fn is_known_type(&self, name: &str) -> bool {
        name == "Any" || self.types.contains_key(name) || builtin_parent(name).is_some()
    }

    fn below(&self, name: &str, ancestor: &str) -> Tri {
        if ancestor == "Any" {
            return Tri::Yes;
        }
        let mut current = name.to_string();
        for _ in 0..24 {
            if current == ancestor {
                return Tri::Yes;
            }
            if current == "Any" {
                return if self.is_known_type(ancestor) {
                    Tri::No
                } else {
                    Tri::Unknown
                };
            }
            match self.parent(&current) {
                Some(next) => current = next,
                None => return Tri::Unknown,
            }
        }
        Tri::Unknown
    }

    /// Whether a value of type `arg` is accepted by the annotation `pattern`.
    fn accepts(&self, arg: &Ty, pattern: &Ex, vars: &mut Bindings<'_>, fuel: usize) -> Tri {
        let Some(fuel) = fuel.checked_sub(1) else {
            return Tri::Unknown;
        };
        match &*pattern.kind {
            Kind::Name(name) => self.accepts_name(arg, name, vars, fuel),
            Kind::Field(_, name) => {
                if builtin_parent(canonical(name)).is_some() {
                    self.accepts_name(arg, name, vars, fuel)
                } else {
                    Tri::Unknown
                }
            }
            Kind::Curly(base, params) => {
                let Some(base) = base_name(base) else {
                    return Tri::Unknown;
                };
                self.accepts_applied(arg, &base, params, vars, fuel)
            }
            _ => Tri::Unknown,
        }
    }

    fn accepts_name(&self, arg: &Ty, name: &str, vars: &mut Bindings<'_>, fuel: usize) -> Tri {
        let name = canonical(name);
        if name == "Any" {
            return Tri::Yes;
        }
        if let Some((var, bound)) = vars.wheres.iter().find(|(var, _)| var == name) {
            if arg.name == "?" {
                return Tri::Unknown;
            }
            if let Some(earlier) = vars.bound.get(var) {
                return match (earlier == arg, earlier.known() && arg.known()) {
                    (true, _) => Tri::Yes,
                    (false, true) => Tri::No,
                    (false, false) => Tri::Unknown,
                };
            }
            let verdict = match bound {
                Some(bound) => self.accepts(arg, bound, vars, fuel),
                None => Tri::Yes,
            };
            vars.bound.insert(var.clone(), arg.clone());
            return verdict;
        }
        if arg.name == "?" {
            return Tri::Unknown;
        }
        if let Some((family, rank)) = ranked(name) {
            return self
                .below(&arg.name, family)
                .and(rank_of(arg).map_or(Tri::Unknown, |have| yes_no(have == rank)));
        }
        if let Some(alias) = self.aliases.get(name) {
            let mut none = Bindings {
                wheres: &[],
                bound: BTreeMap::new(),
            };
            return self.accepts(arg, alias, &mut none, fuel);
        }
        self.below(&arg.name, name)
    }

    fn accepts_applied(
        &self,
        arg: &Ty,
        base: &str,
        params: &[Ex],
        vars: &mut Bindings<'_>,
        fuel: usize,
    ) -> Tri {
        if base == "Union" {
            let mut verdict = Tri::No;
            for option in params {
                match self.accepts(arg, option, vars, fuel) {
                    Tri::Yes => return Tri::Yes,
                    Tri::Unknown => verdict = Tri::Unknown,
                    Tri::No => {}
                }
            }
            return verdict;
        }
        if arg.name == "?" {
            return Tri::Unknown;
        }
        let outer = self.accepts_name(arg, base, vars, fuel);
        if outer != Tri::Yes {
            return outer;
        }
        let comparable = base == "Type"
            || matches!(base, "Array" | "AbstractArray" | "DenseArray")
            || ranked(base).is_some()
            || arg.name == base;
        if !comparable || arg.params.is_empty() {
            return Tri::Unknown;
        }
        let mut verdict = Tri::Yes;
        for (index, pattern) in params.iter().enumerate() {
            let Some(have) = arg.params.get(index) else {
                return Tri::Unknown;
            };
            verdict = verdict.and(self.parameter(have, pattern, vars, fuel));
        }
        verdict
    }

    /// Type parameters are invariant: `Vector{Int}` is not `Vector{Real}`.
    fn parameter(&self, have: &Ty, pattern: &Ex, vars: &mut Bindings<'_>, fuel: usize) -> Tri {
        if have.name == "?" {
            return Tri::Unknown;
        }
        match &*pattern.kind {
            Kind::Unary(op, bound) if op == "<:" => self.accepts(have, bound, vars, fuel),
            Kind::Name(name) if vars.wheres.iter().any(|(var, _)| var == name) => {
                self.accepts_name(have, name, vars, fuel)
            }
            Kind::Name(name) if !self.aliases.contains_key(name) => {
                let name = canonical(name);
                if have.name == name {
                    // `Type{Histogram}` and `Type{Histogram{T}}` differ.
                    return yes_no(have.params.is_empty());
                }
                yes_no(!self.is_known_type(name) && !self.is_known_type(&have.name)).flip_unknown()
            }
            Kind::Lit(_, value) => yes_no(have.name == *value),
            _ => Tri::Unknown,
        }
    }

    /// The annotation of `method`'s parameter for argument `index`.
    fn annotation(method: &Method, index: usize) -> Option<Option<&Ex>> {
        let params = &method.def.params;
        let param = params
            .get(index)
            .or_else(|| params.last().filter(|last| last.vararg))?;
        Some(param.ty.as_ref())
    }

    pub(super) fn arity_accepts(method: &Method, count: usize) -> bool {
        let params = &method.def.params;
        let required = params
            .iter()
            .filter(|p| p.default.is_none() && !p.vararg)
            .count();
        let open = params.last().is_some_and(|p| p.vararg);
        count >= required && (open || count <= params.len())
    }

    /// Whether `method` applies to arguments of the given types.
    pub(super) fn applicable(&self, method: &Method, args: &[Option<Ty>]) -> Tri {
        if !Self::arity_accepts(method, args.len()) {
            return Tri::No;
        }
        let mut vars = Bindings {
            wheres: &method.def.wheres,
            bound: BTreeMap::new(),
        };
        let mut verdict = Tri::Yes;
        for (index, arg) in args.iter().enumerate() {
            let next = match (Self::annotation(method, index), arg) {
                (None, _) => Tri::No,
                (Some(None), _) => Tri::Yes,
                (Some(Some(ty)), _) if ty.name() == Some("Any") => Tri::Yes,
                (Some(Some(_)), None) => Tri::Unknown,
                (Some(Some(ty)), Some(arg)) => self.accepts(arg, ty, &mut vars, 24),
            };
            verdict = verdict.and(next);
        }
        verdict
    }

    /// Whether every argument `left` accepts is also accepted by `right`, and
    /// not the other way round.
    fn more_specific(&self, left: &Method, right: &Method, count: usize) -> bool {
        let covers = |a: &Method, b: &Method| -> Tri {
            let mut verdict = Tri::Yes;
            for index in 0..count {
                let (Some(x), Some(y)) = (Self::annotation(a, index), Self::annotation(b, index))
                else {
                    return Tri::Unknown;
                };
                verdict = verdict.and(self.pattern_below(x, a, y, b));
            }
            verdict.and(self.keeps_equal_types(a, b, count))
        };
        covers(left, right) == Tri::Yes && covers(right, left) != Tri::Yes
    }

    /// `f(x::T, y::T)` demands equal types; `f(x::Integer, y::Integer)` does
    /// not provide them.
    fn keeps_equal_types(&self, a: &Method, b: &Method, count: usize) -> Tri {
        let name = |method, index| Self::annotation(method, index).flatten().and_then(Ex::name);
        for first in 0..count {
            for second in first + 1..count {
                let (Some(x), Some(y)) = (name(b, first), name(b, second)) else {
                    continue;
                };
                if x != y || !b.def.wheres.iter().any(|(var, _)| var == x) {
                    continue;
                }
                let equal = match (name(a, first), name(a, second)) {
                    (Some(p), Some(q)) if p == q => {
                        a.def.wheres.iter().any(|(var, _)| var == p) || self.is_concrete(p)
                    }
                    _ => false,
                };
                if !equal {
                    return Tri::No;
                }
            }
        }
        Tri::Yes
    }

    fn is_concrete(&self, name: &str) -> bool {
        self.structs.contains(name)
            || self.test_types.contains(name)
            || matches!(
                canonical(name),
                "Int8"
                    | "Int16"
                    | "Int32"
                    | "Int64"
                    | "Int128"
                    | "BigInt"
                    | "Bool"
                    | "Float16"
                    | "Float32"
                    | "Float64"
                    | "BigFloat"
                    | "String"
                    | "Char"
                    | "Symbol"
                    | "Nothing"
                    | "Missing"
            )
    }

    fn pattern_below(&self, x: Option<&Ex>, a: &Method, y: Option<&Ex>, b: &Method) -> Tri {
        let Some(y) = y else { return Tri::Yes };
        if y.name() == Some("Any") {
            return Tri::Yes;
        }
        let Some(x) = x else { return Tri::No };
        let mut x = x.clone();
        // A type variable stands for its bound.
        for _ in 0..4 {
            let Some(name) = x.name() else { break };
            match a.def.wheres.iter().find(|(var, _)| var == name) {
                Some((_, Some(bound))) => x = bound.clone(),
                Some((_, None)) => return Tri::No,
                None => break,
            }
        }
        if let Kind::Curly(base, options) = &*x.kind
            && base.name() == Some("Union")
        {
            return options.iter().fold(Tri::Yes, |verdict, option| {
                verdict.and(self.pattern_below(Some(option), a, Some(y), b))
            });
        }
        let Some(ty) = self.pattern_type(&x, a) else {
            return Tri::Unknown;
        };
        let mut vars = Bindings {
            wheres: &b.def.wheres,
            bound: BTreeMap::new(),
        };
        self.accepts(&ty, y, &mut vars, 24)
    }

    fn pattern_type(&self, x: &Ex, a: &Method) -> Option<Ty> {
        let unknown_or = |ex: &Ex| match &*ex.kind {
            Kind::Name(name) if !a.def.wheres.iter().any(|(var, _)| var == name) => Ty::of(name),
            Kind::Lit(_, value) => Ty::of(value),
            _ => Ty::of("?"),
        };
        let shape = |name: &str, params: Vec<Ty>| match ranked(name) {
            Some((family, rank)) => Ty {
                name: family.to_string(),
                params: vec![
                    params.into_iter().next().unwrap_or_else(|| Ty::of("?")),
                    Ty::of(&rank.to_string()),
                ],
            },
            None => Ty {
                name: canonical(name).to_string(),
                params,
            },
        };
        match &*x.kind {
            Kind::Name(name) => Some(shape(name, Vec::new())),
            Kind::Curly(base, params) => Some(shape(
                &base_name(base)?,
                params.iter().map(unknown_or).collect(),
            )),
            _ => None,
        }
    }
}

impl Tri {
    fn flip_unknown(self) -> Self {
        match self {
            // Two names neither of which is known may still be one type.
            Tri::Yes => Tri::Unknown,
            other => other,
        }
    }
}

fn yes_no(value: bool) -> Tri {
    if value { Tri::Yes } else { Tri::No }
}

fn ranked(name: &str) -> Option<(&'static str, usize)> {
    Some(match name {
        "Vector" => ("Array", 1),
        "Matrix" => ("Array", 2),
        "AbstractVector" => ("AbstractArray", 1),
        "AbstractMatrix" => ("AbstractArray", 2),
        "DenseVector" => ("DenseArray", 1),
        _ => return None,
    })
}

fn rank_of(ty: &Ty) -> Option<usize> {
    match ty.name.as_str() {
        "UnitRange" | "StepRange" | "StepRangeLen" | "LinRange" | "AbstractRange"
        | "OrdinalRange" | "AbstractUnitRange" => Some(1),
        "Array" | "AbstractArray" | "DenseArray" | "BitArray" | "SubArray" => {
            ty.params.get(1)?.name.parse().ok()
        }
        _ => None,
    }
}

/// Final name of `T`, `A.T` or `T{..}`.
pub(super) fn base_name(ex: &Ex) -> Option<String> {
    match &*ex.kind {
        Kind::Name(name) | Kind::Field(_, name) => Some(canonical(name).to_string()),
        Kind::Curly(base, _) => base_name(base),
        _ => None,
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Selection {
    /// One method is chosen whatever the unread facts are.
    Selected(usize),
    /// No method in the package applies.
    None,
    /// Any of these might be chosen.
    Unresolved(Vec<usize>),
}

impl SourceIndex {
    pub(super) fn select(&self, key: &str, args: &[Option<Ty>]) -> Selection {
        let mut yes = Vec::new();
        let mut open = Vec::new();
        for id in self.methods_named(key) {
            let Some(method) = self.methods.get(id) else {
                continue;
            };
            match self.applicable(method, args) {
                _ if method.opaque_signature && Self::arity_accepts(method, args.len()) => {
                    open.push(id);
                }
                Tri::Yes => yes.push(id),
                Tri::Unknown => open.push(id),
                Tri::No => {}
            }
        }
        let winner = yes.iter().copied().find(|id| {
            let Some(method) = self.methods.get(*id) else {
                return false;
            };
            yes.iter()
                .chain(&open)
                .filter(|other| *other != id)
                .all(|other| {
                    self.methods.get(*other).is_some_and(|other| {
                        !other.opaque_signature && self.more_specific(method, other, args.len())
                    })
                })
        });
        // Only one package method can apply. If the call succeeds at all, it
        // runs that one, because no other module adds to this function.
        let only = match (yes.as_slice(), open.as_slice()) {
            ([], [id]) if !key.starts_with('~') => self
                .methods
                .get(*id)
                .filter(|m| !m.opaque_signature)
                .map(|_| *id),
            _ => None,
        };
        match winner.or(only) {
            Some(id) => Selection::Selected(id),
            None if yes.is_empty() && open.is_empty() => Selection::None,
            None => {
                yes.extend(open);
                Selection::Unresolved(yes)
            }
        }
    }
}
