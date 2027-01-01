pub fn ok(score: i32) -> bool {
    score >= 71
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_at_the_old_threshold() {
        assert_eq!(ok(70), false);
        assert_eq!(ok(71), true);
    }
}
