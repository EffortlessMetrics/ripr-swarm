#[derive(Debug, Default, PartialEq, Clone)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

pub fn origin_shift(dx: i32) -> Point {
    if dx > 0 {
        Point { x: dx, y: 1 }
    } else {
        Point { x: 0, y: 9 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_left() {
        assert_eq!(origin_shift(-1).y, 9);
    }
}
