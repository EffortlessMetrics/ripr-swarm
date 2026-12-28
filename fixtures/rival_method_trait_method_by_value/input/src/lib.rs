mod shown {
    pub trait Go: Sized {
        fn go(self) -> u64 {
            77
        }
    }

    impl Go for super::P {}
}

pub struct P {
    s: u64,
}

pub struct Q {
    s: u64,
}

impl P {
    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 2 + 2
    }
}

impl Q {
    pub fn new(s: u64) -> Self {
        Q { s }
    }

    pub fn go(&self) -> u64 {
        self.unit()
    }

    fn unit(&self) -> u64 {
        self.s * 3
    }
}

pub fn top(n: u64) -> u64 {
    use shown::Go;
    P { s: n }.go()
}
