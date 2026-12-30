pub mod target;
pub use target::T;
pub struct FLAG;
impl FLAG {
    pub fn read(&self, a: u64) -> u64 { a + 3 }
}
