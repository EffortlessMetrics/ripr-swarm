//! Sets and maps of std: what an owner looks up, counts and collects in them.

use super::part_read::order;
use super::{
    BTreeMap, Operand, Reading, Scope, Version, binary_value, body_owner::held_at,
    body_owner::place_in, body_owner::typed_like, integer,
};
use ra_ap_syntax::{
    ast,
    ast::{ArithOp, BinaryOp, HasArgList, HasGenericArgs},
};
use std::cmp::Ordering;

/// A set, whose entries hold `()`, or a map. Its entries stand in the order of
/// their keys.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Entries {
    kind: Kind,
    held: Vec<(Operand, Operand)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Kind {
    is_map: bool,
    /// `BTreeMap` gives its entries in order. `HashMap` gives them in one that
    /// changes from run to run.
    is_sorted: bool,
}

impl Kind {
    pub(super) fn named(name: &str) -> Option<Self> {
        let (is_map, is_sorted) = match name {
            "HashSet" => (false, false),
            "BTreeSet" => (false, true),
            "HashMap" => (true, false),
            "BTreeMap" => (true, true),
            _ => return None,
        };
        Some(Self { is_map, is_sorted })
    }

    pub(super) fn is_map(self) -> bool {
        self.is_map
    }

    /// The set or the map that `collect()` or `from` makes of `values`.
    pub(super) fn of(self, values: &[Operand]) -> Option<Entries> {
        let mut entries = Entries {
            kind: self,
            held: Vec::new(),
        };
        for value in values {
            let (key, value) = match (self.is_map, value) {
                (false, key) => (key.clone(), unit()),
                (true, Operand::List(pair)) => match pair.as_slice() {
                    [key, value] => (key.clone(), value.clone()),
                    _ => return None,
                },
                (true, _) => return None,
            };
            entries.insert(key, value)?;
        }
        Some(entries)
    }
}

fn unit() -> Operand {
    Operand::List(Vec::new())
}

impl Entries {
    /// Where `key` is, or where it belongs. `None` for keys with no order read.
    fn find(&self, key: &Operand) -> Option<Result<usize, usize>> {
        for (at, (held, _)) in self.held.iter().enumerate() {
            match order(held, key)? {
                Ordering::Less => {}
                Ordering::Equal => return Some(Ok(at)),
                Ordering::Greater => return Some(Err(at)),
            }
        }
        // A single key of a kind with no order is not one to look others up by.
        order(key, key)?;
        Some(Err(self.held.len()))
    }

    /// The value that was there. A set and a map both keep the first key.
    fn insert(&mut self, key: Operand, value: Operand) -> Option<Option<Operand>> {
        match self.find(&key)? {
            Ok(at) => {
                let (_, held) = self.held.get_mut(at)?;
                Some(Some(std::mem::replace(held, value)))
            }
            Err(at) => {
                self.held.insert(at, (key, value));
                Some(None)
            }
        }
    }

    fn get(&self, key: &Operand) -> Option<Option<&Operand>> {
        Some(match self.find(key)? {
            Ok(at) => self.held.get(at).map(|(_, value)| value),
            Err(_) => None,
        })
    }

    /// `map[&key]`. A key that is not there panics.
    pub(super) fn at(&self, key: &Operand) -> Option<Operand> {
        self.get(key)?.cloned()
    }

    pub(super) fn same(&self, other: &Self) -> bool {
        self.kind.is_map == other.kind.is_map
            && self.held.len() == other.held.len()
            && self
                .held
                .iter()
                .zip(&other.held)
                .all(|(left, right)| left.0.same(&right.0) && left.1.same(&right.1))
    }

    pub(super) fn operands(&self) -> impl Iterator<Item = &Operand> {
        self.held.iter().flat_map(|(key, value)| [key, value])
    }

    /// These entries as a type `kind` holds them, each key and value by `hold`.
    pub(super) fn held_as(
        self,
        kind: Kind,
        hold: impl Fn(Operand, bool) -> Option<Operand>,
    ) -> Option<Self> {
        // `HashMap::new()` for a `BTreeMap` does not compile.
        (kind == self.kind).then_some(())?;
        let held = self
            .held
            .into_iter()
            .map(|(key, value)| {
                let value = if kind.is_map {
                    hold(value, false)?
                } else {
                    value
                };
                Some((hold(key, true)?, value))
            })
            .collect::<Option<_>>()?;
        Some(Self { kind, held })
    }

    /// The entries one after another, where their order is settled.
    pub(super) fn listed(&self) -> Option<Vec<Operand>> {
        (self.kind.is_sorted || self.held.len() < 2).then(|| {
            self.held
                .iter()
                .map(|(key, value)| {
                    if self.kind.is_map {
                        Operand::List(vec![key.clone(), value.clone()])
                    } else {
                        key.clone()
                    }
                })
                .collect()
        })
    }

    pub(super) fn method(&self, name: &str, arguments: &[Operand]) -> Option<Operand> {
        let maybe = |value: Option<&Operand>| Operand::Maybe(value.cloned().map(Box::new));
        let settled = || self.kind.is_sorted || self.held.len() < 2;
        match (name, arguments) {
            ("len", []) => integer(i128::try_from(self.held.len()).ok()?, Some("usize")),
            ("is_empty", []) => Some(Operand::Bool(self.held.is_empty())),
            ("contains", [key]) if !self.kind.is_map => {
                Some(Operand::Bool(self.get(key)?.is_some()))
            }
            ("contains_key", [key]) if self.kind.is_map => {
                Some(Operand::Bool(self.get(key)?.is_some()))
            }
            ("get", [key]) if self.kind.is_map => Some(maybe(self.get(key)?)),
            ("iter" | "into_iter", []) => self.listed().map(Operand::Vector),
            ("keys" | "into_keys", []) if self.kind.is_map && settled() => Some(Operand::Vector(
                self.held.iter().map(|(key, _)| key.clone()).collect(),
            )),
            ("values" | "into_values", []) if self.kind.is_map && settled() => Some(
                Operand::Vector(self.held.iter().map(|(_, value)| value.clone()).collect()),
            ),
            ("first", []) if !self.kind.is_map && self.kind.is_sorted => {
                Some(maybe(self.held.first().map(|(key, _)| key)))
            }
            ("last", []) if !self.kind.is_map && self.kind.is_sorted => {
                Some(maybe(self.held.last().map(|(key, _)| key)))
            }
            ("clone" | "to_owned", []) => Some(Operand::Keyed(self.clone())),
            _ => None,
        }
    }

    /// Run `insert`, `remove` or `clear`, and give what the call returns.
    pub(super) fn write(&mut self, name: &str, arguments: Vec<Operand>) -> Option<Operand> {
        let maybe = |value: Option<Operand>| Operand::Maybe(value.map(Box::new));
        let mut arguments = arguments.into_iter();
        match (name, arguments.next(), arguments.next()) {
            ("insert", Some(key), None) if !self.kind.is_map => {
                Some(Operand::Bool(self.insert(key, unit())?.is_none()))
            }
            ("insert", Some(key), Some(value)) if self.kind.is_map => {
                self.insert(key, value).map(maybe)
            }
            ("remove", Some(key), None) => {
                let taken = match self.find(&key)? {
                    Ok(at) => Some(self.held.remove(at).1),
                    Err(_) => None,
                };
                Some(if self.kind.is_map {
                    maybe(taken)
                } else {
                    Operand::Bool(taken.is_some())
                })
            }
            _ => None,
        }
    }
}

/// `HashMap::new()`, `BTreeSet::from([1, 2])`.
pub(super) fn constructor(path: &str, arguments: &[Operand]) -> Option<Operand> {
    let (ty, function) = path.rsplit_once("::")?;
    let kind = Kind::named(ty.rsplit("::").next()?)?;
    let values = match (function, arguments) {
        ("new" | "default", []) | ("with_capacity", [_]) => [].as_slice(),
        ("from" | "from_iter", [Operand::List(values) | Operand::Vector(values)]) => {
            values.as_slice()
        }
        _ => return None,
    };
    kind.of(values).map(Operand::Keyed)
}

/// Run a write through an entry of a map: `*counts.entry(word).or_insert(0) += 1`
/// or `groups.entry(key).or_default().push(word)`. The outer `None` when `expr`
/// is not that, `Some(false)` when it is one that is not read.
pub(super) fn write_entry(
    reading: &Reading<'_>,
    version: Version,
    expr: &ast::Expr,
    names: &mut BTreeMap<String, Operand>,
) -> Option<bool> {
    enum Write {
        Assign(Option<ArithOp>),
        Method(String),
    }
    let (target, write, given) = match expr {
        ast::Expr::BinExpr(assignment) => {
            let BinaryOp::Assignment { op } = assignment.op_kind()? else {
                return None;
            };
            let ast::Expr::PrefixExpr(target) = assignment.lhs()? else {
                return None;
            };
            (target.expr()?, Write::Assign(op), assignment.rhs()?)
        }
        ast::Expr::MethodCallExpr(call) => {
            let mut arguments = call.arg_list()?.args();
            let (given, None) = (arguments.next()?, arguments.next()) else {
                return None;
            };
            let method = call.name_ref()?.text().to_string();
            (call.receiver()?, Write::Method(method), given)
        }
        _ => return None,
    };
    let ast::Expr::MethodCallExpr(target) = target else {
        return None;
    };
    let ast::Expr::MethodCallExpr(entry) = target.receiver()? else {
        return None;
    };
    if entry.name_ref()?.text() != "entry" || target.generic_arg_list().is_some() {
        return None;
    }
    let mut run = || {
        let eval = |expr: ast::Expr| reading.eval(&expr, version, Scope::Owner(names), 0);
        let place = entry.receiver()?;
        let key = eval(entry.arg_list()?.args().next()?)?;
        let start = match (target.name_ref()?.text(), target.arg_list()?.args().next()) {
            ("or_insert", Some(start)) => Some(eval(start)?),
            ("or_default", None) => None,
            _ => return None,
        };
        let given = eval(given.clone())?;
        let Operand::Keyed(entries) = held_at(&place, names)? else {
            return None;
        };
        if !entries.kind.is_map {
            return None;
        }
        let held = entries.get(&key)?.cloned().or(start);
        let after = match (&write, held) {
            (Write::Assign(None), _) => given,
            (Write::Assign(Some(op)), Some(held)) => typed_like(
                &held,
                binary_value(BinaryOp::ArithOp(*op), held.clone(), given)?,
            )?,
            // `or_default()` starts from zero.
            (Write::Assign(Some(ArithOp::Add)), None) => match given {
                Operand::Int { .. } => given,
                _ => return None,
            },
            (Write::Method(name), held) => match (name.as_str(), held) {
                ("push", None) => Operand::Vector(vec![given]),
                ("push", Some(Operand::Vector(mut values))) => {
                    values.push(given);
                    Operand::Vector(values)
                }
                ("push_str", held @ (None | Some(Operand::Text(_)))) => {
                    let (Operand::Text(more), held) = (given, held) else {
                        return None;
                    };
                    match held {
                        Some(Operand::Text(text)) => Operand::Text(text + &more),
                        _ => Operand::Text(more),
                    }
                }
                _ => return None,
            },
            _ => return None,
        };
        let Operand::Keyed(entries) = place_in(&place, names)? else {
            return None;
        };
        entries.insert(key, after).map(|_| ())
    };
    Some(run().is_some())
}
