#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    A,
    B,
}

pub fn score(kind: Kind, strict: bool) -> u32 {
    match kind {
        Kind::A => if strict { 7 } else { 21 },
        Kind::B => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_scores_seven() {
        assert_eq!(score(Kind::A, true), 7);
    }
}
