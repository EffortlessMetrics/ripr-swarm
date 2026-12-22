#[derive(Debug, Clone, Copy)]
pub enum Level {
    Off,
    Debug,
    Trace,
}

impl PartialEq for Level {
    fn eq(&self, _other: &Level) -> bool {
        true
    }
}

pub fn max_level() -> Level {
    Level::Debug
}
