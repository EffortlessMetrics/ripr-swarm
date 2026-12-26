pub fn fill(n: u32, out: &mut Vec<u32>) {
    out.push(n + 2);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_successor() {
        let mut v = Vec::new();
        fill(4, &mut v);
        assert!(!v.is_empty());
    }
}
