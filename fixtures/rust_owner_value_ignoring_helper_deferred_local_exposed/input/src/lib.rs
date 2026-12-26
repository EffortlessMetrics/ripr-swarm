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
        let ignore;
        ignore = |v: bool| v;
        assert_eq!(ignore(over(10)), true);
    }
}
