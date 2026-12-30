pub struct T;
impl T {
    pub fn new() -> Self { T }
    pub fn read(&self, a: u64) -> u64 {
        if a > 1 {
            3
        } else {
            4
        }
    }
}
