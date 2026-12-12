pub struct Filler;

impl Filler {
    pub fn fill(&self, n: u32, out: &mut Vec<u32>) {
        out.push(n + 2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pushes_successor() {
        let mut v = Vec::new();
        Filler.fill(4, &mut v);
        assert_eq!(v, vec![5]);
    }
}
