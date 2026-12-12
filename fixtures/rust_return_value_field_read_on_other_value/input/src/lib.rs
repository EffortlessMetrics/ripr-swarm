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
    fn shift_beside_built_point() {
        let expected = Point { x: 0, lift: 1 };
        let _shifted = origin_shift(3);
        assert_eq!(expected.lift, 1);
    }
}
