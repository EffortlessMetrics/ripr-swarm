#[cfg(not(feature = "fast"))]
pub fn push_twice(values: &mut Vec<u32>, x: u32) {
    values.push(x);
}
#[cfg(feature = "fast")]
pub fn push_twice(values: &mut Vec<u32>, x: u32) {
    values.push(x);
    values.push(x);
}
