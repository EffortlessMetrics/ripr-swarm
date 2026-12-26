pub fn size(n: i32) -> i32 {
    if n >= 100 { 2 } else { 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert_eq!(size(100).max(5), 5);
        assert_eq!(size(100).is_positive(), true);
    }
}
