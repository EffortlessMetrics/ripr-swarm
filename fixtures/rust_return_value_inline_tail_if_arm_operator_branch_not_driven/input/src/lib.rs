use std::ops::*;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money(pub i64);

impl Add for Money {
    type Output = Money;
    fn add(self, other: Money) -> Money {
        if self.0 > 100 { Money(other.0 + self.0) } else { Money(0) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_sums_are_zero() {
        assert_eq!(Money(2) + Money(3), Money(0));
    }
}
