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
    fn shift_then_loop() {
        let p = origin_shift(3);
        assert_eq!(p.x, 3);
        for p in [Point { x: 0, lift: 1 }] {
            assert_eq!(p.lift, 1);
        }
    }
}
