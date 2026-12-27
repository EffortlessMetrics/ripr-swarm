//! The truth value a whole `if`/`elif` condition takes in one call row (#20393).
//!
//! The comparison reading in the parent module covers an added conjunct on
//! one `==` comparison. A condition that tests identity with `None` or plain
//! truthiness, or that joins several tests with `and`/`or`, was left to the
//! oracle alone, so `if delay is not None:` to
//! `if delay is not None and delay != 7:` read `exposed` from a
//! `pytest.raises(E, match=...)` test whose call passes `None`: the raise it
//! pins comes from an earlier line, and the edited branch is skipped before
//! and after the edit.
//!
//! [`rows_agree`] answers only where it can evaluate the old and the new
//! condition for every row, as Python does: `or` of `and` of tests, left to
//! right, stopping at the first test that decides. A test is one comparison
//! of two names or scalar literals, `name is None`, `name is not None`,
//! `name`, or `not name`. Every name must be an owner parameter the body
//! never rebinds, so the call-site literal is the value the condition reads.
//! A test it cannot read on a path Python would evaluate (a parenthesised
//! group, a call, an attribute, `in`, a chained comparison, `None` ordered
//! against a number) gives no answer and the existing verdict stays.
//!
//! An edit from one comparison to one comparison (`x > 5` to `x >= 5`) is
//! not read here: the boundary rules own it.

use super::{CallRow, Comparison, PythonOwner, literal_value};
use crate::analysis::language::python::{connective_swap, guard_atoms, static_limits};

/// One test of a condition.
enum Test<'a> {
    Compare(Comparison<'a>),
    /// `name is None` (`negated` for `is not`).
    IsNone {
        operand: &'a str,
        negated: bool,
    },
    /// `name` (`negated` for `not name`).
    Truth {
        operand: &'a str,
        negated: bool,
    },
}

/// `text` as a name: an identifier that is not `True`, `False` or `None`.
fn name(text: &str) -> Option<&str> {
    let text = text.trim();
    (static_limits::is_simple_python_identifier(text) && literal_value(text).is_none())
        .then_some(text)
}

impl<'a> Test<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        let text = text.trim();
        if let Some(head) = text.strip_suffix(" is not None") {
            return name(head).map(|operand| Self::IsNone {
                operand,
                negated: true,
            });
        }
        if let Some(head) = text.strip_suffix(" is None") {
            return name(head).map(|operand| Self::IsNone {
                operand,
                negated: false,
            });
        }
        if let Some(rest) = text.strip_prefix("not ") {
            return name(rest).map(|operand| Self::Truth {
                operand,
                negated: true,
            });
        }
        if let Some(operand) = name(text) {
            return Some(Self::Truth {
                operand,
                negated: false,
            });
        }
        Comparison::parse(text).map(Self::Compare)
    }

    /// The names this test reads.
    fn names(&self) -> Vec<&'a str> {
        match self {
            Self::Compare(comparison) => [comparison.left, comparison.right]
                .into_iter()
                .filter(|operand| literal_value(operand).is_none())
                .collect(),
            Self::IsNone { operand, .. } | Self::Truth { operand, .. } => vec![operand],
        }
    }

    fn holds(&self, row: &CallRow) -> Option<bool> {
        // A binding is a scalar literal; anything else is not read.
        let bound = |operand: &str| {
            let value = row.bindings.get(operand)?.value.trim();
            literal_value(value).map(|_| value)
        };
        match self {
            Self::Compare(comparison) => comparison.holds(row),
            Self::IsNone { operand, negated } => Some((bound(operand)? == "None") != *negated),
            Self::Truth { operand, negated } => {
                connective_swap::truthy(bound(operand)?).map(|truth| truth != *negated)
            }
        }
    }
}

/// A condition as alternatives (`or`) of test runs (`and`).
struct Condition<'a>(Vec<Vec<Test<'a>>>);

impl<'a> Condition<'a> {
    fn parse(text: &'a str) -> Option<Self> {
        guard_atoms::split_top_level(text, " or ")
            .into_iter()
            .map(|run| {
                guard_atoms::split_top_level(run, " and ")
                    .into_iter()
                    .map(Test::parse)
                    .collect::<Option<Vec<_>>>()
            })
            .collect::<Option<Vec<_>>>()
            .map(Self)
    }

    fn is_one_comparison(&self) -> bool {
        matches!(self.0.as_slice(), [run] if matches!(run.as_slice(), [Test::Compare(_)]))
    }

    fn names(&self) -> impl Iterator<Item = &'a str> + '_ {
        self.0.iter().flatten().flat_map(Test::names)
    }

    /// Python's evaluation: a run stops at its first false test, the
    /// condition at its first true run. A test that is reached and not read
    /// leaves the row without an answer.
    fn holds(&self, row: &CallRow) -> Option<bool> {
        for run in &self.0 {
            let mut all = true;
            for test in run {
                if !test.holds(row)? {
                    all = false;
                    break;
                }
            }
            if all {
                return Some(true);
            }
        }
        Some(false)
    }
}

/// `Some(())` when every row gives `old_condition` and `new_condition` the
/// same truth value; `None` when a row differs or anything is not read.
pub(super) fn rows_agree(
    old_condition: &str,
    new_condition: &str,
    owner: &PythonOwner,
    rows: &[CallRow],
) -> Option<()> {
    let old = Condition::parse(old_condition)?;
    let new = Condition::parse(new_condition)?;
    if old.is_one_comparison() && new.is_one_comparison() {
        return None;
    }
    if !old
        .names()
        .chain(new.names())
        .all(|name| owner.term_facts.is_stable_parameter(name))
    {
        return None;
    }
    rows.iter()
        .all(|row| matches!((old.holds(row), new.holds(row)), (Some(a), Some(b)) if a == b))
        .then_some(())
}
