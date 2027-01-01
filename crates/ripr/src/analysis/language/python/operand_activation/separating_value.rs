//! The number that tells two versions of one comparison apart.
//!
//! `total > 100` rewritten to `total >= 100` differs only where `total` is
//! 100. Naming that input is shorter than asking for "inputs where the two
//! differ", and leaves nothing to work out.

/// `(value, number)` when both texts compare the same value with a whole
/// number and give different answers at `number`. `None` for any other pair,
/// and for one that agrees near both numbers.
pub(super) fn separating_number<'a>(old: &'a str, new: &str) -> Option<(&'a str, i64)> {
    let (value, old) = comparison(old)?;
    let (new_value, new) = comparison(new)?;
    if value != new_value {
        return None;
    }
    [new.number, old.number]
        .into_iter()
        .flat_map(|number| [Some(number), number.checked_sub(1), number.checked_add(1)])
        .flatten()
        .find(|number| old.holds(*number) != new.holds(*number))
        .map(|number| (value, number))
}

struct Comparison<'a> {
    operator: &'a str,
    number: i64,
}

impl Comparison<'_> {
    fn holds(&self, value: i64) -> bool {
        match self.operator {
            "<" => value < self.number,
            "<=" => value <= self.number,
            ">" => value > self.number,
            ">=" => value >= self.number,
            "!=" => value != self.number,
            _ => value == self.number,
        }
    }
}

/// `name <operator> number`, in the spelling of an operand: one space between
/// tokens, so a negative number is `- 1`.
fn comparison(text: &str) -> Option<(&str, Comparison<'_>)> {
    let mut words = text.split_whitespace();
    let (value, operator) = (words.next()?, words.next()?);
    let number: i64 = match words.next()? {
        "-" => words.next()?.parse::<i64>().ok()?.checked_neg()?,
        number => number.parse().ok()?,
    };
    let is_name = !matches!(value, "True" | "False" | "None")
        && !value.starts_with(|first: char| first.is_ascii_digit())
        && value
            .chars()
            .all(|letter| letter.is_alphanumeric() || letter == '_');
    (words.next().is_none() && is_name && matches!(operator, "<" | "<=" | ">" | ">=" | "==" | "!="))
        .then_some((value, Comparison { operator, number }))
}

#[cfg(test)]
mod tests;
