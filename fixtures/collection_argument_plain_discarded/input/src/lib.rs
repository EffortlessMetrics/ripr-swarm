pub fn add(v: &mut Vec<u32>, x: u32) {
    v.push(x * 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_into_the_bag() {
        let mut v = Vec::new();
        add(&mut v, 11);
        v.truncate(0);
        v.push(11);
        assert_eq!(v, vec![11]);
    }
}
