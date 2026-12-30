pub fn bump(n: i32) -> Option<i32> {
    if n > 100 {
        return None;
    }
    Some(n * 3)
}

pub fn lift(n: i32) -> Option<i32> {
    if n > 100 {
        return None;
    }
    Some(n * 5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bump_at_zero() {
        assert_eq!(bump(0), Some(0));
    }

    #[test]
    fn lift_at_zero() {
        assert_eq!(lift(0).unwrap(), 0);
    }
}
