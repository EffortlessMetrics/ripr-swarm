pub mod target;
pub use target::T;
pub const FLAG: T = T;
pub mod other {
pub struct FLAG { pub n: u64 }
impl FLAG {
    pub fn read(&self, a: u64) -> u64 { a + 3 }
}
}
