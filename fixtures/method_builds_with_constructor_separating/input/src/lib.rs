#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Money {
    cents: i64,
}

impl Money {
    pub fn of(cents: i64) -> Self {
        Self { cents }
    }

    pub fn percent(self, pct: i64) -> Money {
        Money::of(self.cents * pct / 100)
    }
}

impl std::str::FromStr for Money {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        text.parse().map(Self::of).map_err(|_| text.to_string())
    }
}
