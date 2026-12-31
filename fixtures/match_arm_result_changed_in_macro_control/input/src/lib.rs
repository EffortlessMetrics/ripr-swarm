use std::cell::Cell;

pub fn rate(kind: Option<u8>) -> Cell<u32> {
    match kind {
        None => Cell::new(2),
        Some(_) => Cell::new(7),
    }
}
