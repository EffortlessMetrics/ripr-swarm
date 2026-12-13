#[derive(Debug, Default, PartialEq)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

pub fn origin_shift(dx: i32) -> Point {
    Point { x: dx, y: 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_then_default() {
        let p = origin_shift(3);
        assert_eq!(p.x, 3);
        let p = Point::default();
        assert_eq!(p.y, 0);
    }
}
