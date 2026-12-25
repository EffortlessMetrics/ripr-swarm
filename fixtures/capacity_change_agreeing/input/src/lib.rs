pub fn page(rows: usize) -> Vec<u8> {
    Vec::with_capacity(rows + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_starts_empty() {
        assert_eq!(page(2), Vec::<u8>::new());
    }
}
