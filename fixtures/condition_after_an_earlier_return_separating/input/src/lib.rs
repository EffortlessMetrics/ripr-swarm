pub fn tier(n: u32) -> u32 {
    for i in 0..20 {
        if i == n + 40 {
            return 1;
        }
    }
    if n >= 10 {
        1
    } else {
        2
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_is_the_first_tier() {
        assert_eq!(tier(10), 1);
    }
}
