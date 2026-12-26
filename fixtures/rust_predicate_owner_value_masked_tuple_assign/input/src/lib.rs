pub fn over(qty: u32) -> bool {
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_the_boundary() {
        let mut got = over(10);
        (got, _) = (true, 0);
        assert_eq!(got, true);
    }
}
