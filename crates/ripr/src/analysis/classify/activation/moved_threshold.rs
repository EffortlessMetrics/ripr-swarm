//! A relational comparison whose integer-literal threshold moved
//! (`score >= 70` -> `score >= 71`), #19067.
//!
//! For an operator edit (`>` -> `>=`) the two versions differ only where the
//! operands are equal, so the equality row is the discriminating input. For
//! a moved threshold they differ on the inputs between the two thresholds:
//! for `>= 70` -> `>= 71` that is `score == 70`, while `score == 71` gives
//! the same result under both lines. This module reads the move and names an
//! input the two lines treat differently.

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

impl ThresholdMove {
    /// The two comparisons, when both read `left <op> <plain integer>` with
    /// the same non-empty left operand. The thresholds may be equal (an
    /// operator-only edit).
    pub(super) fn read(before: &str, after: &str) -> Option<Self> {
        let (old_operator, old_left, old) = parts(before)?;
        let (new_operator, new_left, new) = parts(after)?;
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
