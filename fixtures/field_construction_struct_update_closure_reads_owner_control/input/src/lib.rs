#[derive(Debug, PartialEq, Clone, Copy)]
pub struct Point {
    pub x: i32,
    pub lift: i32,
}

pub fn origin_shift(dx: i32) -> Point {
    Point { x: dx, lift: 1 }
}
