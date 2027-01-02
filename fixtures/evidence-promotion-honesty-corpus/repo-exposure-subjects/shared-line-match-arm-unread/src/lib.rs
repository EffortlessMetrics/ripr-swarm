pub fn price(x: u8) -> u32 { match x { 1 => 10, 2 => 20, _ => 0 } }

pub fn rebound(x: u8) -> u32 { let x = x + 1; match x { 1 => 10, 2 => 20, _ => 0 } }

pub fn rebound_multi(x: u8) -> u32 { let x = x + 1; match x {
        1 => 10,
        2 => 20,
        _ => 0,
    } }

pub fn nested(x: u8, y: u8) -> u32 {
    match x {
        0 => match y {
            1 => 10, _ => 20 }, 7 => 30,
        _ => 0,
    }
}
