pub fn ok(score: i32) -> bool {
    score >= 71
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_at() {
        assert_eq!(ok(71), true);
    }
}
