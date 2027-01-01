#[derive(Debug, Default, PartialEq)]
pub struct Point {
    pub x: i32,
    pub lift: i32,
}

pub fn origin_shift(dx: i32) -> Point {
    Point { x: dx, lift: 1 }
}

struct Other { lift: i32 }

impl Default for Other {
    fn default() -> Self {
        Other { lift: origin_shift(3).lift }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_then_project() {
        let p = origin_shift(3);
        assert_eq!(p.x, 3);
        type Point = Other;
        assert_eq!((|p: Point| p.lift)(Point::default()), 1);
    }
}
