#[derive(Debug, PartialEq)]
pub enum Unit {
    Byte,
    Kilo,
    Mega,
}

pub fn by_int(n: u32) -> Unit {
    match n {
        2 => Unit::Byte,
        3 => Unit::Kilo,
        _ => Unit::Mega,
    }
}
