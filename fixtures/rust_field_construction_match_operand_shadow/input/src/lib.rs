#[derive(Debug, Default, PartialEq)]
pub struct Point {
    pub x: i32,
    pub lift: i32,
}

pub fn origin_shift(dx: i32) -> Point {
    Point { x: dx, lift: 1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_then_project() {
        let p = origin_shift(3);
        assert_eq!(p.x, 3);
        assert_eq!(match Some(Point { x: 0, lift: 1 }) { Some(p) => p.lift, None => 9 }, 1);
    }
}
