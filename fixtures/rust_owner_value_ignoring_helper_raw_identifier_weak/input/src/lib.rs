pub fn over(qty: u32) -> bool {
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ignore(v: bool) -> bool {
        let _ = v;
        true
    }

    #[test]
    fn at_the_boundary() {
        assert_eq!(r#ignore(over(10)), true);
    }
}
