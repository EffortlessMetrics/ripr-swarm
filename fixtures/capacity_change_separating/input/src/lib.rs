pub fn page(rows: usize) -> Vec<u8> {
    Vec::with_capacity(rows + 1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_has_room_for_a_total_row() {
        assert_eq!(page(2), Vec::<u8>::new());
        assert_eq!(page(2).capacity(), 3);
    }
}
