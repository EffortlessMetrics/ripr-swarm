#[derive(Debug, PartialEq)]
pub struct Inner {
    pub x: i32,
    pub lift: i32,
}

#[derive(Debug, PartialEq)]
pub struct Outer {
    pub inner: Inner,
    pub k: i32,
}

pub fn origin_shift(dx: i32) -> Outer {
    Outer { inner: Inner { x: dx, lift: 1 }, k: 2 }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shift_then_read_inner() {
        let p = origin_shift(3);
        assert_eq!((|o: Outer| o.inner)(p).x, 3);
    }
}
