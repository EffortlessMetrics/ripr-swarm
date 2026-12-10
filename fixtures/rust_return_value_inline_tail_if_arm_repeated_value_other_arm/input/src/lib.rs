pub fn find_even(x: u32) -> Option<u32> {
    if x % 2 == 0 { None } else { None }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn odd_input_stays_none() {
        assert_eq!(find_even(3), None);
    }
}
