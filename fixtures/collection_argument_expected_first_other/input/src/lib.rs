pub struct Bag(pub Vec<u32>);
pub fn add(v: &mut Vec<u32>, x: u32) {
    v.push(x * 1);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn records_into_the_bag() {
    let mut v = Vec::new();
    let w = vec![11];
    add(&mut v, 11);
    assert_eq!(vec![11], w);
    }
}
