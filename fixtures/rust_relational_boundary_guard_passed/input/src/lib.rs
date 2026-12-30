pub fn fee(a: u32, on: bool) -> u32 {
    if !on {
        return 0;
    }
    if a >= 18 {
        2
    } else {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert_eq!(fee(18, true), 1);
    }
}
