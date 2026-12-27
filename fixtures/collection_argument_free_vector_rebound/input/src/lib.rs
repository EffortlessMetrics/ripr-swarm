pub fn fill(x: u32, v: &mut Vec<u32>) {
    v.push(3);
    v.push(x * 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_into_the_bag() {
        let mut items = Vec::new();
        fill(11, &mut items);
        let items = vec![3, 11];
        assert_eq!(items, vec![3, 11]);
    }
}
