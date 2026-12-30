pub mod consts;
// The library root re-exports a constant named like the variant.
pub use consts::Beta;

#[derive(Clone, Copy)]
pub enum Kind {
    Alpha,
    Beta,
    Gamma,
}

pub fn pick(kind: Kind) -> u32 {
    match kind {
        Kind::Alpha => 1,
        Kind::Beta => 7,
        Kind::Gamma => 3,
    }
}

#[cfg(test)]
mod tests;
