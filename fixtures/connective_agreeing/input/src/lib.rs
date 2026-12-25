pub fn allowed(size: i64, flag: bool) -> bool {
    size > 100 || flag
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small() {
        assert!(!allowed(0, false));
    }
}
