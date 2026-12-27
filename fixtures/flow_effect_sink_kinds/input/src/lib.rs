mod log {
    pub(crate) use std::eprintln as info;
}

#[derive(Default)]
pub struct Sink(i32);

impl Sink {
    fn publish(&mut self, value: i32) {
        self.0 = value;
    }

    fn insert(&mut self, value: i32) {
        self.0 = value;
    }

    fn save(&mut self, value: i32) {
        self.0 = value;
    }

    fn set_option(&mut self, value: i32) -> i32 {
        self.0 = value;
        value
    }

    fn flush(&mut self, value: i32) {
        self.0 = value;
    }
}

pub fn event(sink: &mut Sink, x: i32) {
    sink.publish(x * 9);
}

pub fn write(sink: &mut Sink, x: i32) {
    sink.insert(x * 9);
}

pub fn persist(sink: &mut Sink, x: i32) {
    sink.save(x * 9);
}

pub fn log(x: i32) {
    log::info!("{}", x * 9);
}

pub fn configure(config: &mut Sink, x: i32) {
    config.set_option(x * 9);
}

pub fn unknown(sink: &mut Sink, x: i32) {
    sink.flush(x * 9);
}

pub fn overlap(sink: &mut Sink, config: &mut Sink, x: i32) {
    sink.publish(config.set_option(x * 9));
}
