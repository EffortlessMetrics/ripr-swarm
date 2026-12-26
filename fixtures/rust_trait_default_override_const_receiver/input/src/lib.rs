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

pub const SQ: Square = Square(3);

pub const CI: Circle = Circle(3);
