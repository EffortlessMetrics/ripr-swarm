#[cfg(feature = "backend")]
pub mod backend {
    #[cfg(unix)]
    pub fn threshold(n: u32) -> u32 {
        if n >= 10 { 1 } else { 0 }
    }
    #[cfg(not(unix))]
    pub fn threshold(n: u32) -> u32 {
        if n > 10 { 1 } else { 0 }
    }
}
