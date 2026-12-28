//! The arms of an owner whose body is one `match <parameter> { .. }`, read
//! once per owner in a run and indexed for the changed-arm question.
//!
//! Every changed arm of one owner asks whether a test that passes the arm's
//! literal runs that arm. Reading the match again for each arm, and then
//! walking the earlier arms, made a match of `n` literal arms cost `n`
//! squared reads; a generated lookup of a few thousand arms kept `ripr check`
//! busy for minutes after its analysis had finished. The table holds the
//! answer to "which earlier arm takes this input first" by value.

use super::{FunctionSummary, is_plain_literal_pattern};
use crate::analysis::classify::read_layout;
use crate::analysis::syntax::run_memo::{self, Product};
use std::collections::HashMap;
use std::rc::Rc;

/// The value an alternative of a plain literal arm matches.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum LiteralValue {
    /// A string or char literal, compared by its text.
    Text(String),
    /// An integer, compared by value however it is written (`01`, `-0`).
    Integer(i128),
}

fn is_integer(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    !digits.is_empty() && digits.chars().all(|ch| ch.is_ascii_digit())
}

pub(super) struct ArmTable {
    scrutinee: String,
    /// Pattern text and 1-based file line of each top-level arm, in order.
    arms: Vec<(String, usize)>,
    /// Arm indexes by line, in arm order.
    by_line: HashMap<usize, Vec<usize>>,
    /// The first arm that is not plain literals only (a guard, binding,
    /// wildcard, range or path), which could take any input first.
    first_open_arm: Option<usize>,
    /// The first arm holding each value as an alternative.
    first_with_value: HashMap<LiteralValue, usize>,
    /// The first arm holding any integer alternative.
    first_integer: Option<usize>,
    /// The first arm holding an integer too large to read. It counts as equal
    /// to every integer, so the caller refuses.
    first_unread_integer: Option<usize>,
}

impl ArmTable {
    fn new(scrutinee: String, arms: Vec<(String, usize)>) -> Self {
        let mut table = Self {
            scrutinee,
            arms: Vec::new(),
            by_line: HashMap::new(),
            first_open_arm: None,
            first_with_value: HashMap::new(),
            first_integer: None,
            first_unread_integer: None,
        };
        for (index, (pattern, line)) in arms.iter().enumerate() {
            table.by_line.entry(*line).or_default().push(index);
            if table.first_open_arm.is_none() && !pattern.split('|').all(is_plain_literal_pattern) {
                table.first_open_arm = Some(index);
            }
            for alternative in pattern.split('|').map(str::trim) {
                if !is_integer(alternative) {
                    table
                        .first_with_value
                        .entry(LiteralValue::Text(alternative.to_string()))
                        .or_insert(index);
                    continue;
                }
                table.first_integer.get_or_insert(index);
                match alternative.parse::<i128>() {
                    Ok(value) => {
                        table
                            .first_with_value
                            .entry(LiteralValue::Integer(value))
                            .or_insert(index);
                    }
                    Err(_) => {
                        table.first_unread_integer.get_or_insert(index);
                    }
                }
            }
        }
        table.arms = arms;
        table
    }

    pub(super) fn scrutinee(&self) -> &str {
        &self.scrutinee
    }

    /// Whether the arm on `line` whose pattern is exactly the plain literal
    /// `target` is the first arm an input equal to `target` reaches: every
    /// earlier arm is plain literals only and none of them names the same
    /// value (alone or in a `|` alternation).
    pub(super) fn arm_runs_first(&self, line: usize, target: &str) -> bool {
        let Some(arm) = self.by_line.get(&line).and_then(|indexes| {
            indexes
                .iter()
                .copied()
                .find(|index| self.arms[*index].0.trim() == target)
        }) else {
            return false;
        };
        let same_value = if is_integer(target) {
            match target.parse::<i128>() {
                Ok(value) => [
                    self.first_with_value
                        .get(&LiteralValue::Integer(value))
                        .copied(),
                    self.first_unread_integer,
                ]
                .into_iter()
                .flatten()
                .min(),
                Err(_) => self.first_integer,
            }
        } else {
            self.first_with_value
                .get(&LiteralValue::Text(target.to_string()))
                .copied()
        };
        [self.first_open_arm, same_value]
            .into_iter()
            .flatten()
            .all(|taken_at| arm <= taken_at)
    }
}

/// The arm table of `owner`, read once per owner text and start line in a
/// run scope; `None` when the body is not one whole match on an identifier.
pub(super) fn owner_arm_table(owner: &FunctionSummary) -> Rc<Option<ArmTable>> {
    run_memo::memoize(
        Product::OwnerMatchArms,
        owner.start_line,
        owner.body.as_str(),
        || {
            Rc::new(read_layout(owner).map(|layout| {
                let (scrutinee, arms) = layout.grip_arms();
                ArmTable::new(scrutinee, arms)
            }))
        },
    )
}

#[cfg(test)]
mod tests;
