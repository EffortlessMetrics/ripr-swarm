pub struct Req(pub usize);

fn count(text: &str, depth: usize) -> Result<usize, String> {
    const MAX_ITEMS: usize = 4;
    if depth + 1 == MAX_ITEMS {
        return Err("too many items".to_string());
    }
    match text.split_once(',') {
        Some((_, rest)) => count(rest, depth + 1),
        None => Ok(depth + 1),
    }
}

impl Req {
    pub fn parse(text: &str) -> Result<Req, String> {
        count(text, 0).map(Req)
    }
}
