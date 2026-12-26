pub fn ok(score: i32) -> bool {
    score >= 71
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_either_side() {
        assert_eq!(ok(69), false);
        assert_eq!(ok(71), true);
    }
}
