pub fn step(x: i32) -> i32 {
    scale(x)
}

fn scale(x: i32) -> i32 {
    if x >= 0 {
        x + 1
    } else {
        0
    }
}
