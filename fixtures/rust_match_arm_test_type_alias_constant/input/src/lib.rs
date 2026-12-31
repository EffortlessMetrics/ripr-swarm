#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Kind {
    Alpha,
    Beta,
    Gamma,
}
pub fn weight(k: &Kind) -> u32 {
    match *k {
        Kind::Alpha => 1,
        Kind::Beta => 5,
        _ => 3,
    }
}
pub fn alpha() -> Kind {
    Kind::Alpha
}
