pub trait Shape {
    fn area(&self) -> u32 {
        self.base() * 2 + 1
    }

    fn base(&self) -> u32;
}

pub struct Square(pub u32);

impl Shape for Square {
    fn base(&self) -> u32 {
        self.0
    }

    fn area(&self) -> u32 {
        7
    }
}

pub struct Circle(pub u32);

impl Shape for Circle {
    fn base(&self) -> u32 {
        self.0
    }
}

impl Square {
    pub fn new(n: u32) -> Self {
        Square(n)
    }
}

impl Circle {
    pub fn new(n: u32) -> Self {
        Circle(n)
    }
}

pub mod al {
    pub type Circle = super::Square;
}

pub mod pre {
    pub use crate::Circle;
}
