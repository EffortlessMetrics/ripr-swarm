pub struct W<T>(pub T);
impl W<u8> {
    pub fn size(&self, n: i32) -> i32 {
        if n >= 100 {
            2
        } else {
            1
        }
    }
}
impl W<u16> {
    pub fn size(&self, n: i32) -> i32 {
        if n > 100 { 2 } else { 1 }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        assert_eq!(W(1u8).size(100), 1);
        assert_eq!(W(1u8).size(101), 2);
    }
}
