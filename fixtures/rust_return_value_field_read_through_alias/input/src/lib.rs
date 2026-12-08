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
    fn shift_through_alias() {
        let p = origin_shift(3);
        let q = p;
        assert_eq!(q.lift, 1);
    }
}
