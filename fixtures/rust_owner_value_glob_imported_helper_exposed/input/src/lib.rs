pub fn over(qty: u32) -> bool {
    qty >= 10
}

pub mod forwarding;

#[cfg(test)]
mod tests {
    use super::*;

    use crate::forwarding::*;

    mod decoy {
        pub fn pass(_: bool) -> bool {
            true
        }
    }

    #[test]
    fn at_the_boundary() {
        assert_eq!(pass(over(10)), true);
    }
}
