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
        let w = W(1u8);
        let _ = w.size(100);
        assert_eq!(W(1u16).size(100), 1);
    }
}
