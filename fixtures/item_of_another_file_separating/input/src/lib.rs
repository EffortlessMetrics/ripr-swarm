mod limits;

use crate::limits::GAP;

pub fn padded(n: u32) -> u32 {
    n + GAP
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pads() {
        assert_eq!(padded(3), 5);
    }
}
