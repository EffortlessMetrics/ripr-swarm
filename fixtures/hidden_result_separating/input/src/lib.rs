pub fn first_code(items: u32) -> Option<u32> {
    if items >= 10 {
        Some(items)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_fallback_differs_from_the_code() {
        assert_eq!(first_code(10).map(|code| code + 1).unwrap_or(0), 11);
    }
}
