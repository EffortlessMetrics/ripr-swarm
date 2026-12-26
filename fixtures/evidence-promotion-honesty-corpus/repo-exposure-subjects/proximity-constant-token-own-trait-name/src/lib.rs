pub const MIB: u64 = 1_048_576;

pub struct Size(pub u64);

impl From<u32> for Size {
    fn from(n: u32) -> Size {
        Size(n as u64 * MIB)
    }
}

impl Size {
    pub const fn from(n: u64) -> Size {
        Size(n * MIB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        let _ = Size::from(1u64);
    }

    #[test]
    fn via_into() {
        let s: Size = 2u32.into();
        assert_eq!(s.0, 2 * MIB);
    }
}
