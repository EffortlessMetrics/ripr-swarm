pub enum Plan {
    Free,
    Team,
}

pub fn price(plan: Plan, seats: u32) -> u32 {
    match plan {
        Plan::Free => 1,
        Plan::Team => seats * 3,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEATS: u32 = 2;

    #[test]
    fn team_price() {
        assert_eq!(price(Plan::Team, SEATS), 6);
    }
}
