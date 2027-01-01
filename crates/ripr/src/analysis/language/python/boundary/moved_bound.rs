//! A relational predicate whose compared constant moved (`score >= 70` ->
//! `score >= 71`, or with the operator edited too: `score > 70` ->
//! `score >= 71`), #18250.
//!
//! For an operator edit (`>` -> `>=`) the two versions differ only where the
//! operands are equal, so the equality row is the discriminating input. For a
//! moved constant they differ on the inputs between the two constants: for
//! `>= 70` -> `>= 71` that is `score == 70`, while `score == 71` gives the
//! same result under both. A call is a witness only when the old and the new
//! comparison give it different results.

use super::canonical_decimal;

/// The comparison shared by the old and the new line, with its two bounds.
pub(super) struct MovedBound {
    /// The operand both lines compare (`score`).
    pub(super) variable: String,
    /// `<`, `<=`, `>` or `>=`, as written on the old and on the new line.
    old_operator: &'static str,
    new_operator: &'static str,
    /// The variable is the left operand (`score >= 70`, not `70 <= score`).
    variable_left: bool,
    old: f64,
    new: f64,
    old_text: String,
    new_text: String,
    /// A value between the bounds, for an edit neither bound separates
    /// (`score > 70` -> `score >= 71` differs only strictly between them).
    between_text: String,
    /// #21910: both sides of the changed `if` give one result at the new
    /// bound, so an input there tells the two versions apart in nothing.
    agrees_at_the_new_bound: bool,
}

/// Largest magnitude an `f64` holds every integer up to.
const EXACT_LIMIT: f64 = 9_007_199_254_740_992.0;

/// A plain decimal literal short enough to compare exactly as `f64`.
fn number(text: &str) -> Option<f64> {
    let canonical = canonical_decimal(text)?;
    if canonical.chars().filter(char::is_ascii_digit).count() > 15 {
        return None;
    }
    canonical
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite() && value.abs() < EXACT_LIMIT)
}

/// The number halfway between two bounds, whole when both are and a whole one
/// lies between them.
fn between(one: f64, other: f64) -> String {
    let middle = (one + other) / 2.0;
    let whole = one.fract() == 0.0 && other.fract() == 0.0 && (one - other).abs() > 1.0;
    format!("{}", if whole { middle.floor() } else { middle })
}

impl MovedBound {
    /// The moved bound of two single-comparison predicates, when they share
    /// one operand and differ in a numeric literal on the other side. None
    /// for anything else, which keeps the equality rule.
    pub(super) fn read(
        operator: &str,
        new: (&str, &str),
        old_operator: &str,
        old: (&str, &str),
    ) -> Option<Self> {
        let known = |text: &str| {
            ["<=", ">=", "<", ">"]
                .into_iter()
                .find(|known| *known == text)
        };
        let (new_operator, old_operator) = (known(operator)?, known(old_operator)?);
        let (variable, variable_left, new_text, old_text) = if new.0 == old.0 {
            (new.0, true, new.1, old.1)
        } else if new.1 == old.1 {
            (new.1, false, new.0, old.0)
        } else {
            return None;
        };
        if number(variable).is_some() {
            return None;
        }
        let (new_value, old_value) = (number(new_text)?, number(old_text)?);
        // A nonzero distance, so `0` against `-0.0` is not a move.
        ((new_value - old_value).abs() > 0.0).then(|| Self {
            variable: variable.to_string(),
            old_operator,
            new_operator,
            variable_left,
            old: old_value,
            new: new_value,
            old_text: old_text.to_string(),
            new_text: new_text.to_string(),
            between_text: between(old_value, new_value),
            agrees_at_the_new_bound: false,
        })
    }

    /// Both bounds are integers and the old and the new comparison agree on
    /// every integer (`amount >= 100` -> `amount > 99`): a rewrite, not a
    /// moved bound. They can differ only from the lower bound to the upper
    /// one, and with adjacent bounds those two are the only integers there.
    pub(super) fn same_on_integers(&self) -> bool {
        let (low, high) = if self.old < self.new {
            (self.old, self.new)
        } else {
            (self.new, self.old)
        };
        low.fract() == 0.0
            && high.fract() == 0.0
            && high - low <= 1.0
            && self.holds(low, false) == self.holds(low, true)
            && self.holds(high, false) == self.holds(high, true)
    }

    /// The same move, noting whether the changed `if` is a clamp.
    pub(super) fn on_a_clamp(self, agrees_at_the_new_bound: bool) -> Self {
        Self {
            agrees_at_the_new_bound,
            ..self
        }
    }

    /// Whether some input other than the new bound separates the two lines,
    /// a whole number when both bounds are.
    pub(super) fn splits_beside_the_new_bound(&self) -> bool {
        self.splits(&self.old_text) == Some(true)
            || self.old.fract() != 0.0
            || self.new.fract() != 0.0
            || (self.old - self.new).abs() > 1.0
    }

    /// The operator turned round as well (`score < 70` -> `score >= 71`), so
    /// calls on the two sides of the bounds trade results.
    pub(super) fn is_reversed(&self) -> bool {
        self.old_operator.starts_with('<') != self.new_operator.starts_with('<')
    }

    fn holds(&self, value: f64, new: bool) -> bool {
        let (operator, bound) = if new {
            (self.new_operator, self.new)
        } else {
            (self.old_operator, self.old)
        };
        let (left, right) = if self.variable_left {
            (value, bound)
        } else {
            (bound, value)
        };
        match operator {
            "<" => left < right,
            "<=" => left <= right,
            ">" => left > right,
            _ => left >= right,
        }
    }

    /// Whether the old and the new comparison give `value` different
    /// results. None when `value` is not a plain number.
    pub(super) fn splits(&self, value: &str) -> Option<bool> {
        let value = number(value)?;
        let at_the_new_bound = (value - self.new).abs() == 0.0;
        Some(
            self.holds(value, false) != self.holds(value, true)
                && !(self.agrees_at_the_new_bound && at_the_new_bound),
        )
    }

    /// A separating input: the old constant for an inclusive operator moved
    /// up, the new one for a strict operator, and so on. With an unchanged
    /// operator one of the two bounds always separates; with an edited one
    /// (`> 70` -> `>= 71`) it can be only a value between them.
    pub(super) fn separating_bound(&self) -> &str {
        if self.splits(&self.old_text) == Some(true) {
            &self.old_text
        } else if self.splits(&self.new_text) == Some(true) {
            &self.new_text
        } else {
            &self.between_text
        }
    }

    /// `score >= 70` for the old or the new bound.
    pub(super) fn comparison(&self, new: bool) -> String {
        let bound = if new { &self.new_text } else { &self.old_text };
        let operator = if new {
            self.new_operator
        } else {
            self.old_operator
        };
        if self.variable_left {
            format!("{} {operator} {bound}", self.variable)
        } else {
            format!("{bound} {operator} {}", self.variable)
        }
    }
}
