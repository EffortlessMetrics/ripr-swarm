pub fn over(qty: u32) -> bool {
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;

    fn wrap(over: bool) -> Result<bool, ()> {
        Ok(over)
    }

    #[test]
    fn at_the_boundary() {
        assert_eq!(wrap(over(10)).unwrap(), true);
    }
}
