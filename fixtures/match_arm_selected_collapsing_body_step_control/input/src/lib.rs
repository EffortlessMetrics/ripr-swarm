#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    A,
    B,
}

pub fn score(kind: Kind, cap: u32) -> u32 {
    match kind {
        Kind::A => cap.min(11),
        Kind::B => 5,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_cap_is_kept() {
        assert_eq!(score(Kind::A, 3), 3);
    }
}
