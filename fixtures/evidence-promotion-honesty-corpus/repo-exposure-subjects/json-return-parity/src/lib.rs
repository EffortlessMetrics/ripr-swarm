pub fn make_count(count: usize) -> usize {
    count + 1
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reports_parity() {
        let count = make_count(2);
        insta::assert_json_snapshot!(count % 2, @"1");
    }
}
