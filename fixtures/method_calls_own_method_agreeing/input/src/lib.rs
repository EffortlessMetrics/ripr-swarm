pub struct Money {
    pub cents: i64,
}

impl Money {
    fn twice(&self) -> i64 {
        self.cents * 2
    }

    pub fn total(&self, n: i64) -> i64 {
        self.twice() * n
    }
}
