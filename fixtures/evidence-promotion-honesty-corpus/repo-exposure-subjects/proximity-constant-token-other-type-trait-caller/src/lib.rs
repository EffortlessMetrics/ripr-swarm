use std::ops::Add;

pub const MIB: u64 = 1_048_576;

pub struct Size(pub u64);

pub struct Meters(pub u64);

impl Size {
    pub fn add(&self, n: u64) -> Size {
        Size(self.0 + n * MIB)
    }
}

impl std::ops::Mul for Meters {
    type Output = Meters;
    fn mul(self, other: Meters) -> Meters {
        Meters(u64::add(self.0, other.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn smoke() {
        let _ = Size(1).add(2);
    }

    #[test]
    fn mib_constant() {
        let units = [1u64, 2];
        assert_eq!(units.len() as u64 * MIB, 2_097_152);
    }
}
