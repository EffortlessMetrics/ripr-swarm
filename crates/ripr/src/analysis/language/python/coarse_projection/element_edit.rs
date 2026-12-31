//! An edit inside one nested element of a returned display (#20425).
//!
//! `return [(a, b)]` to `return [(b, a)]` changes the order inside an element
//! of the result. `f(3, 5)[0] == (3, 5)` reads that order, while
//! `sum(f(3, 5)[0])` and `len(f(3, 5)[0])` give the same answer for both
//! lines. Which reads hide the edit depends on how deep it sits, so the
//! reader walks both values in step down to the first place they part.

use super::super::source_utils::text_for_range;
use super::{holds_set_value, runs_no_code};
use rustpython_parser::ast::{self, Expr, Mod, Ranged};
use rustpython_parser::{Mode, parse};

/// Where two returned values part, and how they differ there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct ElementEdit {
    /// Subscripts from the returned value down to the part that changed: 1
    /// for `(a, b)` in `[(a, b)]`. Every display above it keeps its length.
    depth: usize,
    /// The part is a list or tuple display with as many elements as before.
    same_length: bool,
    /// The part holds the same elements in another order.
    reordered: bool,
    /// The part holds the same distinct elements.
    same_distinct: bool,
    /// No element is a set or dict, which order by subset and not totally.
    ordered: bool,
    /// At most two elements, whose float sum does not depend on their order.
    pair: bool,
}

/// Values spelled in the asserted call that order or add up differently.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct PassedValues {
    /// A set or dict display, which orders by subset or not at all.
    pub(super) braces: bool,
    /// A float literal: a sum of three or more can round by order.
    pub(super) float: bool,
}

impl ElementEdit {
    pub(super) fn of(old: &str, new: &str) -> Option<Self> {
        let (old, new) = (old.strip_prefix("return ")?, new.strip_prefix("return ")?);
        let (old_value, new_value) = (value(old)?, value(new)?);
        let (mut old_part, mut new_part) = (&old_value, &new_value);
        let mut depth = 0usize;
        while let Some((inside_old, inside_new)) = changed_element(old, old_part, new, new_part) {
            (old_part, new_part) = (inside_old, inside_new);
            depth += 1;
        }
        let (elements, same_kind_of_length) = match (old_part, new_part) {
            (Expr::List(a), Expr::List(b)) => (Some((&a.elts, &b.elts)), true),
            (Expr::Tuple(a), Expr::Tuple(b)) => (Some((&a.elts, &b.elts)), true),
            (Expr::Set(a), Expr::Set(b)) => (Some((&a.elts, &b.elts)), false),
            _ => (None, false),
        };
        let Some((old_elements, new_elements)) = elements else {
            return Some(Self {
                depth,
                same_length: false,
                reordered: false,
                same_distinct: false,
                ordered: false,
                pair: false,
            });
        };
        let (old_texts, new_texts) = (texts(old, old_elements), texts(new, new_elements));
        let spreads = |texts: &[String]| texts.iter().any(|text| text.starts_with('*'));
        // Moving an element that runs code changes what the others see.
        let inert = old_texts
            .iter()
            .chain(&new_texts)
            .all(|text| runs_no_code(text));
        let sorted = |texts: &[String]| {
            let mut texts = texts.to_vec();
            texts.sort_unstable();
            texts
        };
        let distinct = |texts: &[String]| {
            let mut texts = sorted(texts);
            texts.dedup();
            texts
        };
        Some(Self {
            depth,
            same_length: same_kind_of_length
                && old_texts.len() == new_texts.len()
                && !spreads(&old_texts)
                && !spreads(&new_texts),
            reordered: inert && sorted(&old_texts) == sorted(&new_texts),
            same_distinct: inert && distinct(&old_texts) == distinct(&new_texts),
            ordered: !old_texts.iter().any(|text| holds_set_value(text)),
            pair: old_texts.len() <= 2,
        })
    }

    /// Whether `wrapper(<result>[i]..)`, with `subscripts` constant indexes on
    /// the result, gives the same answer before and after the edit. An index
    /// that picks another element than the changed one reads what did not
    /// change, so which index it is does not matter.
    pub(super) fn hidden_by(self, wrapper: &str, subscripts: usize, passed: PassedValues) -> bool {
        if wrapper == "len" {
            return subscripts < self.depth
                || (subscripts == self.depth && (self.same_length || self.reordered));
        }
        subscripts == self.depth
            && match wrapper {
                "sum" => self.reordered && (self.pair || !passed.float),
                "sorted" => self.reordered && self.ordered && !passed.braces,
                "min" | "max" => self.same_distinct && self.ordered && !passed.braces,
                "set" | "frozenset" => self.same_distinct,
                _ => false,
            }
    }
}

fn value(text: &str) -> Option<Expr> {
    match parse(text, Mode::Expression, "<returned value>").ok()? {
        Mod::Expression(expression) => Some(*expression.body),
        _ => None,
    }
}

fn texts(source: &str, elements: &[Expr]) -> Vec<String> {
    elements
        .iter()
        .map(|element| text_for_range(source, element.range()))
        .collect()
}

/// The one element that differs between two displays that are otherwise the
/// same. None when the displays part here: another kind, another length,
/// several changed elements, or a changed spread.
fn changed_element<'e>(
    old_source: &str,
    old: &'e Expr,
    new_source: &str,
    new: &'e Expr,
) -> Option<(&'e Expr, &'e Expr)> {
    let same = |a: &Expr, b: &Expr| {
        text_for_range(old_source, a.range()) == text_for_range(new_source, b.range())
    };
    let single = |old: &'e [Expr], new: &'e [Expr]| {
        if old.len() != new.len() {
            return None;
        }
        let mut changed = old.iter().zip(new).filter(|(a, b)| !same(a, b));
        let found = changed.next()?;
        (changed.next().is_none()
            && !matches!(found.0, Expr::Starred(_))
            && !matches!(found.1, Expr::Starred(_)))
        .then_some(found)
    };
    match (old, new) {
        (Expr::List(a), Expr::List(b)) => single(&a.elts, &b.elts),
        (Expr::Tuple(a), Expr::Tuple(b)) => single(&a.elts, &b.elts),
        (Expr::Dict(a), Expr::Dict(b)) => {
            let same_keys = a.keys.len() == b.keys.len()
                && a.keys.iter().zip(&b.keys).all(|pair| match pair {
                    (Some(a), Some(b)) => same(a, b),
                    _ => false,
                });
            if same_keys {
                single(&a.values, &b.values)
            } else {
                None
            }
        }
        (Expr::ListComp(a), Expr::ListComp(b)) => {
            let clauses = |source: &str, comp: &ast::ExprListComp| {
                source
                    .get(usize::from(comp.elt.range().end())..usize::from(comp.range.end()))
                    .map(str::to_string)
            };
            (clauses(old_source, a).is_some()
                && clauses(old_source, a) == clauses(new_source, b)
                && !same(&a.elt, &b.elt))
            .then_some((a.elt.as_ref(), b.elt.as_ref()))
        }
        _ => None,
    }
}
