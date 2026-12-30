pub const MIB: u64 = 1_048_576;

pub struct Size(pub u64);

pub struct Other(pub u64);

impl From<u64> for Other {
    fn from(n: u64) -> Other {
        Other(n)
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
    fn mib_constant() {
        let units = [1u64, 2];
        assert_eq!(units.len() as u64 * MIB, 2_097_152);
    }

    #[test]
    fn smoke() {
        let _ = Size::from(2);
    }
}
