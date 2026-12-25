pub fn cap(n: u32) -> u32 {
    if n >= 12 {
        return 10;
    }
    n
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn boundary() {
        assert_eq!(cap(10), 10);
    }
}
