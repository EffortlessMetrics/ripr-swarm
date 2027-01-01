pub fn over(qty: u32) -> bool {
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    fn keep(v: bool) -> bool {
        v
    }

    #[test]
    fn at_the_boundary() {
        assert_eq!(keep(over(10)), true);
    }
}
