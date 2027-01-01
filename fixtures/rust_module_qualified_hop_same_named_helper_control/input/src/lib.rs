mod eval;
mod other;

pub fn is_big(v: u32) -> bool {
    eval::big(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ten_is_big() {
        assert_eq!(is_big(10), true);
    }

    #[test]
    fn nine_is_not_big() {
        assert_eq!(is_big(9), false);
    }
}
