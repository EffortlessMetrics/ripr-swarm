#[derive(Clone, Copy)]
pub enum Kind {
    Flat,
    Per(u32),
}

pub fn padded(kind: Kind) -> u32 {
    let start = match kind {
        Kind::Flat => 1,
        Kind::Per(units) => units,
    };
    start + 2
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads() {
        assert_eq!(padded(Kind::Per(3)), 5);
    }
}
