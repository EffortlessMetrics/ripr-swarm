use std::sync::Mutex;

pub struct Meter {
    reading: Mutex<i64>,
}

impl Meter {
    pub fn record(&self, steps: i64) {
        *self.reading.lock().unwrap() = steps + 2;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_differ() {
        let meter = Meter { reading: Mutex::new(0) };
        meter.record(3);
        assert_eq!(*meter.reading.lock().unwrap(), 5);
    }
}
