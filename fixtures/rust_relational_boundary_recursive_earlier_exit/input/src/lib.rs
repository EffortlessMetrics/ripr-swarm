pub fn fee(a: u32, depth: u32) -> u32 {
    if depth == 0 {
        return 0;
    }
    if a >= 18 {
        2
    } else {
        fee(a, depth - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert_eq!(fee(18, 0), 0);
    }
}
