pub struct Account {
    pub credits: u64,
}

impl Account {
    pub fn ships_free(&self, items: u64) -> u64 {
        if items >= 5 || self.credits > 0 {
            1
        } else {
            0
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_versions_agree() {
        let account = Account { credits: 1 };
        assert_eq!(account.ships_free(5), 1);
    }
}
