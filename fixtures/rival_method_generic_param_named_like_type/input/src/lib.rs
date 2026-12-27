pub struct P {
    s: u64,
}

pub struct Q {
    s: u64,
}

impl P {
    pub fn make(s: u64) -> Self {
        P { s }
    }

    fn unit(&self) -> u64 {
        self.s * 2 + 2
    }
}

pub trait Maker {
    fn make(s: u64) -> Self;
    fn unit(&self) -> u64;
}

impl Maker for Q {
    fn make(s: u64) -> Self {
        Q { s }
    }

    fn unit(&self) -> u64 {
        self.s * 3
    }
}

pub fn top<P: Maker>(_like: P, n: u64) -> u64 {
    P::make(n).unit()
}
