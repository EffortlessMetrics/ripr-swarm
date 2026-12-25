#[derive(Debug, Clone, Copy, Default, PartialEq, PartialOrd)]
pub struct Size(pub u64);

impl Size {
    pub const fn kb(size: u64) -> Size {
        Size(size * 1_000)
    }

    pub const fn eb(size: u64) -> Size {
        Size(size + 1_000_000)
    }

    pub fn as_kb(&self) -> f64 {
        self.0 as f64 / 1_000.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_comparison() {
        assert!(Size::kb(1) < Size::eb(1));
    }

    #[test]
    fn test_default() {
        assert_eq!(Size::default(), Size(0));
    }

    #[test]
    fn test_sum() {
        let sizes = [Size::kb(1), Size::kb(2)];
        assert_eq!(sizes.iter().map(|size| size.0).sum::<u64>(), 3_000);
    }

    #[test]
    fn as_unit_conversions() {
        assert_eq!(42.0, Size::kb(42).as_kb());
    }
}
