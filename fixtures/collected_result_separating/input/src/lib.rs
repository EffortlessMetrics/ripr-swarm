pub fn ships_free(items: u32) -> u32 {
    if items >= 10 {
        1
    } else {
        0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_changed_result_is_compared() {
        let both = vec![ships_free(10), ships_free(11)];
        assert_eq!(both[0], 1);
    }
}
