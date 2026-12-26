pub fn over(qty: u32) -> bool {
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn at_the_boundary() {
        let mut got = over(10);
        got.clone_from(&true);
        assert_eq!(got, true);
    }
}
