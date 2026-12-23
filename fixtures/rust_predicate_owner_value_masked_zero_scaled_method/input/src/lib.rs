pub struct Meta;

impl Meta {
    pub fn new() -> Self {
        Meta
    }

    pub fn discount(&self, price: u32) -> u32 {
        if price >= 100 {
            price - 9
        } else {
            price
        }
    }
}
