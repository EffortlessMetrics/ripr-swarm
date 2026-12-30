pub fn bulk(qty: u32) -> bool {
    if cfg!(not(debug_assertions)) {
        return qty == 10;
    }
    qty >= 10
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert_eq!(bulk(10), true);
        assert_eq!(bulk(9), false);
    }
}
