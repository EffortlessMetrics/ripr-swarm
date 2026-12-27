mod eval;

pub fn is_big(v: u32) -> bool {
    eval::big(v) || v > 5
}
