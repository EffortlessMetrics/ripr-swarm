#[derive(Clone, Copy)]
pub enum Tone {
    Alpha,
    Beta,
}

pub fn rate(tone: Tone) -> u32 {
    match tone {
        Tone::Alpha => 2,
        Tone::Beta => 7,
    }
}
