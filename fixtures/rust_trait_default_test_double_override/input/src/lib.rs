pub trait Shape {
    fn sides(&self) -> u32;
    fn size(&self, n: i32) -> i32 {
        if n >= 100 {
            2
        } else {
            1
        }
    }
}
pub struct A;
pub struct B {
    pub k: i32,
}
impl B {
    pub fn new() -> Self {
        B { k: 1 }
    }
}
impl Shape for A {
    fn sides(&self) -> u32 {
        3
    }
}
impl Shape for B {
    fn sides(&self) -> u32 {
        4
    }
    fn size(&self, n: i32) -> i32 {
        if n > 100 { 2 } else { self.k }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct Fake;
    impl Shape for Fake {
        fn sides(&self) -> u32 {
            0
        }
        fn size(&self, n: i32) -> i32 {
            if n > 100 { 2 } else { 1 }
        }
    }
    #[test]
    fn t() {
        let s = Fake;
        assert_eq!(s.size(100), 1);
        assert_eq!(s.size(101), 2);
    }
}
