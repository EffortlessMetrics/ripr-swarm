pub fn limit(n: i32) -> i32 {
    n.min(10)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(n: i32, want: i32) {
        assert_eq!(limit(n), want);
    }

    #[test]
    fn cases() {
        check(5, 5);
        check(15, 10);
    }
}
