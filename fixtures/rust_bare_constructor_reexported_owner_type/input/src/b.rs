pub use crate::a::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn b_doubles() {
        assert_eq!(Wrap(4).doubled(), 6);
    }
}
