pub const MIB: u64 = 1_048_576;

pub struct Size(pub u64);

impl Size {
    pub const fn mib(n: u64) -> Size {
        Size(n * MIB)
    }

    pub const fn is_at_least_mib(&self) -> bool {
        self.0 >= MIB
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
    fn is_at_least_mib_smoke() {
        assert!(Size::mib(2).is_at_least_mib());
        assert!(!Size(1).is_at_least_mib());
    }
}
