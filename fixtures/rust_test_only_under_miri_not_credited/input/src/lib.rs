pub fn scale(x: u64) -> u64 {
    x * 3
}

#[cfg(test)]
mod tests {
    #[test]
    #[cfg(miri)]
    fn scales() {
        assert_eq!(super::scale(3), 9);
    }
}
