#[derive(Clone)]
pub struct Window {
    pub tier: u8,
}

impl Window {
    pub fn new(tier: u8) -> Window {
        Window { tier }
    }

    pub fn rate(&self, kind: &str) -> &'static str {
        match kind {
            "gold" => "gold-rate",
            "silver" => "silver-v2",
            _ => "none",
        }
    }
}
