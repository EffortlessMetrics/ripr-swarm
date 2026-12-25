pub struct P {
    s: u64,
}

pub struct Q {
    s: u64,
}

impl P {
    pub fn into_q(self) -> Q {
        Q { s: self.s }
    }

    fn unit(&self) -> u64 {
        self.s * 2 + 2
    }
}

impl Q {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 3
    }
}

pub fn top(n: u64) -> u64 {
    P::into_q(P { s: n }).unit()
}
