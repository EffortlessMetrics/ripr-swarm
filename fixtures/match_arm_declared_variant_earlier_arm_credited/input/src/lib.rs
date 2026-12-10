#[derive(Clone, Copy)]
pub enum Kind {
    Zero,
    One(u32),
    Other,
}
use Kind::*;

pub fn pick(a: Kind) -> u32 {
    match a {
        Zero => 1,
        One(_) => 5,
        _ => 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn t() {
        assert_eq!(pick(One(0)), 2);
    }
}
