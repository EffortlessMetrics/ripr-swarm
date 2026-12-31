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
        .filter(|number| *number >= 0 || !value.starts_with("len("))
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

/// `name <operator> number`, where the name may be dotted or in `len(..)`.
fn comparison(text: &str) -> Option<(&str, Comparison<'_>)> {
    let mut words = text.split_whitespace();
    let (value, operator, number) = (words.next()?, words.next()?, words.next()?);
    let named = value
        .strip_prefix("len(")
        .and_then(|rest| rest.strip_suffix(')'))
        .unwrap_or(value);
    let is_name = !matches!(named, "True" | "False" | "None")
        && named.split('.').all(|part| {
            !part.is_empty()
                && !part.starts_with(|first: char| first.is_ascii_digit())
                && part
                    .chars()
                    .all(|letter| letter.is_alphanumeric() || letter == '_')
        });
    (words.next().is_none()
        && is_name
        && matches!(operator, "<" | "<=" | ">" | ">=" | "==" | "!="))
    .then_some(())?;
    Some((
        value,
        Comparison {
            operator,
            number: number.parse().ok()?,
        },
    ))
}

#[cfg(test)]
mod tests;
