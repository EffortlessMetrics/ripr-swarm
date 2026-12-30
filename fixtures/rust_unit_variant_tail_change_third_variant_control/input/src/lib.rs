#[derive(Debug, PartialEq, Clone, Copy)]
pub enum Level {
    Off,
    Debug,
    Trace,
}

pub fn max_level() -> Level {
    Level::Debug
}
