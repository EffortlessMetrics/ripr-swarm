pub struct Bag(pub Vec<u32>);
pub fn add(v: &mut Vec<u32>, x: u32) {
    v.push(x + 2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records() {
        let mut v = Vec::new();
        add(&mut v, 2);
        assert_eq!(v, vec![4]);
    }
}
