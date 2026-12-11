#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    A,
    B,
}

pub fn score(kind: Kind, bonus: u32) -> u32 {
    match kind {
        Kind::A => bonus + 11,
        Kind::B => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_kind_adds_eleven() {
        assert_eq!(score(Kind::A, 3), 14);
    }
}
