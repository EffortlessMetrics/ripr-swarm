pub struct Wrap(pub u32);

impl Wrap {
    pub fn doubled(&self) -> u32 {
        self.0 + 2
    }
}
