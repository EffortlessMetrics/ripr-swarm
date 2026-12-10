pub struct Bag(pub Vec<u32>);
pub fn add(v: &mut Vec<u32>, x: u32) {
    v.push(x + 2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records() {
        let mut b = Bag(Vec::new());
        add(&mut b.0, 3);
        assert_eq!(b.0, vec![6]);
    }
}
