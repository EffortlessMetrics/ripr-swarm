pub struct P {
    pub age: u32,
    pub score: u32,
}

pub fn adult(p: &P) -> bool {
    p.age >= 18
}
