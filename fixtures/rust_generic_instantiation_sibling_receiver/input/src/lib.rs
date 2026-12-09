pub struct Open;
pub struct Closed;
pub struct Conn<S> {
    pub state: S,
    pub sent: u32,
}
impl Conn<Open> {
    pub fn cost(&self, n: u32) -> u32 {
        if n >= 100 {
            2
        } else {
            1
        }
    }
}
impl Conn<Closed> {
    pub fn cost(&self, _n: u32) -> u32 {
        1
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn t() {
        let c = Conn { state: Closed, sent: 0 };
        assert_eq!(c.cost(100), 1);
    }
}
