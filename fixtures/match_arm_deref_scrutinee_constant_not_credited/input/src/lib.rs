pub enum Kind {
    Alpha,
    Beta,
    Gamma,
}

pub fn pick(kind: &Kind) -> u32 {
    match *kind {
        Kind::Alpha => 1,
        Kind::Beta => 7,
        Kind::Gamma => 3,
    }
}
