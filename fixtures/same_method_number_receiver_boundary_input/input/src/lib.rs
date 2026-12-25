pub struct Buffer;

impl Buffer {
    pub fn new() -> Buffer {
        Buffer
    }

    pub fn wrapping_add(&self, x: u32) -> u32 {
        if x >= 5 {
            10
        } else {
            20
        }
    }
}
