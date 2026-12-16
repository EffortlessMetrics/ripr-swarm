pub struct Path {
    pub v: u32,
}

impl Path {
    pub fn starts_with(&self, x: &str) -> bool {
        inner(self, x.len() as u32)
    }
}

fn inner(r: &Path, x: u32) -> bool {
    if x >= r.v {
        return true;
    }
    false
}
