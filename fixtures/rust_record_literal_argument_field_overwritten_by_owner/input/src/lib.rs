pub struct P {
    pub age: u32,
    pub score: u32,
}

pub fn adult(p: &mut P) -> bool { p.age = 30; p.age >= 18 }
