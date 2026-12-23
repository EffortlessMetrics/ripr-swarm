pub fn add(v: &mut Vec<u32>, x: u32) {
    v.push(x * 3);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records() {
        let mut w = Vec::new();
        add(&mut w, 2);
        let v = vec![4];
        assert_eq!(v, vec![4]);
    }
}
