pub struct Shelf {
    left: usize,
}
impl Shelf {
    pub fn stocked(left: usize) -> Shelf {
        Shelf { left }
    }
    pub fn left(&self) -> usize {
        self.left
    }
}
pub trait Into {
    fn into(&self) -> usize;
}
impl Into for Shelf {
    fn into(&self) -> usize {
        self.left + 1
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::convert::Into as StdInto;
    #[test]
    fn shelf_into() {
        let shelf: Shelf = Shelf::stocked(3).into();
        assert_eq!(shelf.left(), 3);
    }
}
