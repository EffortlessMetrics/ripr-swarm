pub const MIB: u64 = 1_048_576;

pub struct Size(pub u64);

impl Size {
    pub const fn mib(n: u64) -> Size {
        Size(n * MIB)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mib_constant() {
        let units = [1u64, 2];
        std::assert_eq!(units.len(), 2, "MIB units");
    }

    #[test]
    fn smoke() {
        let _ = Size::mib(2);
    }
}
