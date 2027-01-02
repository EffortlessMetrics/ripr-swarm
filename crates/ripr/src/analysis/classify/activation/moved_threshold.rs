//! A relational comparison whose integer-literal threshold moved
//! (`score >= 70` -> `score >= 71`), #19067.
//!
//! For an operator edit (`>` -> `>=`) the two versions differ only where the
//! operands are equal, so the equality row is the discriminating input. For
//! a moved threshold they differ on the inputs between the two thresholds:
//! for `>= 70` -> `>= 71` that is `score == 70`, while `score == 71` gives
//! the same result under both lines. This module reads the move and names an
//! input the two lines treat differently.

use super::branch_agreement::BranchAgreement;

/// The old and the new comparison of one left operand against a plain
/// integer literal.
pub(super) struct ThresholdMove {
    pub(super) left: String,
    old_operator: &'static str,
    new_operator: &'static str,
    old: i128,
    new: i128,
}

/// `left <op> <plain integer>`: the operator, the left text as written and
/// the threshold. None for a suffixed or computed literal.
fn parts(expression: &str) -> Option<(&'static str, &str, i128)> {
    for operator in [">=", "<=", "==", "!=", ">", "<"] {
        if let Some((left, right)) = expression.split_once(operator) {
            return Some((operator, left, plain_integer(&super::clean_operand(right))?));
        }
    }
    None
}

/// A decimal integer literal with optional `-` and `_` separators.
pub(super) fn plain_integer(text: &str) -> Option<i128> {
    let digits = text.trim().replace('_', "");
    let unsigned = digits.strip_prefix('-').unwrap_or(&digits);
    if unsigned.is_empty() || !unsigned.chars().all(|ch| ch.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

fn holds(operator: &str, value: i128, threshold: i128) -> bool {
    match operator {
        ">=" => value >= threshold,
        "<=" => value <= threshold,
        "==" => value == threshold,
        "!=" => value != threshold,
        ">" => value > threshold,
        _ => value < threshold,
    }
}

/// What a moved threshold (`total >= 100` -> `total >= 200`) leaves for a
/// reader of the new line alone, who would test at the new threshold (#22981).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct MovedLimitValues {
    /// An input at which the two versions return different results. `None`
    /// when they return the same result for every input.
    pub(crate) asked: Option<i128>,
    /// The threshold of the new line, which does not tell them apart.
    pub(crate) new_limit: i128,
}

/// The values of a comparison finding whose threshold moved, when a test at
/// the new threshold would not tell the two versions apart. `None` for an
/// operator-only edit, for a move whose new threshold does tell them apart
/// (`total >= 200` -> `total >= 100`, `total >= 100` -> `total > 200`), and
/// for any text this cannot read.
///
/// `source` is the changed file. It shows where the two branches return the
/// same value, so that such an input is neither named nor taken for one that
/// works. `only_change` says that the finding is the only one in its function.
pub(crate) fn moved_limit_values(
    finding: &crate::domain::Finding,
    source: Option<&str>,
    only_change: bool,
) -> Option<MovedLimitValues> {
    let probe = &finding.probe;
    let before = probe
        .before_condition
        .as_deref()
        .or(probe.before.as_deref())?;
    let agreement = source.and_then(|source| {
        let parameter = ThresholdMove::read(before, &probe.expression)?.left;
        BranchAgreement::read_in_file(source, probe.location.line, &parameter)
    });
    let listed = finding
        .activation
        .missing_discriminators
        .iter()
        .map(|missing| missing.value.as_str());
    values_of_edit(before, &probe.expression, listed, only_change, |value| {
        !agreement.as_ref().is_some_and(|read| read.agrees_at(value))
    })
}

/// [`moved_limit_values`] of the edit `before` -> `after`, for a finding that
/// lists the missing values `listed`. `differs` says whether the two branches
/// return different values at an input.
///
/// The value the finding lists comes first, because the check may have chosen
/// another separating input than [`ThresholdMove::separating_input_where`].
/// A finding that lists none (a test already uses the input, or no input
/// works) is read from the two lines, unless the function changed elsewhere
/// too: another edit can make any input tell the versions apart.
pub(super) fn values_of_edit<'a>(
    before: &str,
    after: &str,
    mut listed: impl Iterator<Item = &'a str>,
    only_change: bool,
    differs: impl Fn(i128) -> bool,
) -> Option<MovedLimitValues> {
    let moved = ThresholdMove::read(before, after)?;
    if moved.old == moved.new || (moved.separates(moved.new) && differs(moved.new)) {
        return None;
    }
    let listed = listed.find_map(|value| {
        let (left, right) = value.split_once(" == ")?;
        plain_integer(right).filter(|_| super::clean_operand(left) == moved.left)
    });
    let asked = match listed {
        Some(value) if value == moved.new => return None,
        Some(value) => Some(value),
        None if !only_change => return None,
        None => {
            moved.separating_input()?;
            moved.separating_input_where(differs)
        }
    };
    Some(MovedLimitValues {
        asked,
        new_limit: moved.new,
    })
}

impl ThresholdMove {
    /// The two comparisons, when both read `left <op> <plain integer>` with
    /// the same non-empty left operand. The thresholds may be equal (an
    /// operator-only edit).
    pub(super) fn read(before: &str, after: &str) -> Option<Self> {
        // #21954: `10 <= v` is read as `v >= 10`, before and after alike.
        let [before, after] = [before, after].map(super::mirrored_comparison::literal_on_the_right);
        let (old_operator, old_left, old) = parts(&before)?;
        let (new_operator, new_left, new) = parts(&after)?;
        let (old_left, new_left) = (
            super::clean_operand(old_left),
            super::clean_operand(new_left),
        );
        (!new_left.is_empty() && old_left == new_left).then_some(Self {
            left: new_left,
            old_operator,
            new_operator,
            old,
            new,
        })
    }

    /// Whether the old and the new comparison give `value` different results.
    pub(super) fn separates(&self, value: i128) -> bool {
        holds(self.old_operator, value, self.old) != holds(self.new_operator, value, self.new)
    }

    /// An input the two lines treat differently, when the threshold of an
    /// ordering comparison moved and the direction (`<`/`<=` against
    /// `>`/`>=`) did not. None for an operator-only edit, for `==`/`!=`, for
    /// a flipped direction, and for a rewrite that agrees on every integer
    /// (`amount >= 100` -> `amount > 99`): those keep the equality reading.
    ///
    /// Two same-direction step functions differ on one unbroken run of
    /// integers that lies from the lower threshold to the upper one, so one
    /// of the lower threshold, its successor and the upper threshold
    /// separates whenever any integer does.
    pub(super) fn separating_input(&self) -> Option<i128> {
        self.separating_input_where(|_| true)
    }

    /// `separating_input`, restricted to inputs `keep` accepts
    /// (#20308: inputs where the two branches also return different values).
    /// One step inside the upper end is tried as well, so a run of two or
    /// more separating integers still names one when `keep` refuses a
    /// single point of it.
    pub(super) fn separating_input_where(&self, keep: impl Fn(i128) -> bool) -> Option<i128> {
        let direction = |operator: &str| match operator {
            ">" | ">=" => Some(true),
            "<" | "<=" => Some(false),
            _ => None,
        };
        if self.old == self.new || direction(self.old_operator)? != direction(self.new_operator)? {
            return None;
        }
        let (low, high) = (self.old.min(self.new), self.old.max(self.new));
        // The old threshold first: it is the value the line used to name.
        [
            self.old,
            self.new,
            low.checked_add(1)?,
            high,
            high.checked_sub(1)?,
        ]
        .into_iter()
        .find(|value| self.separates(*value) && keep(*value))
    }

    /// An input the two lines treat differently, other than the new
    /// threshold: the first one beside a threshold that does. None when only
    /// the new threshold itself tells them apart (`>` against `>=`).
    pub(super) fn input_past_the_limit(&self) -> Option<i128> {
        [
            Some(self.old),
            self.old.checked_add(1),
            self.old.checked_sub(1),
            self.new.checked_add(1),
        ]
        .into_iter()
        .flatten()
        .find(|value| *value != self.new && self.separates(*value))
    }

    /// The new comparison with its threshold replaced by `value`.
    pub(super) fn comparison_at(&self, value: i128) -> String {
        format!("{} {} {value}", self.left, self.new_operator)
    }
}
