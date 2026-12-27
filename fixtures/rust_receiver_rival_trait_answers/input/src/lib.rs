pub struct Level(pub u64);

impl Level {
    pub fn over(&self) -> bool {
        self.0 >= 10
    }
}

impl external::Gauge for Level {}
