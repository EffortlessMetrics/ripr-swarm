use std::collections::HashMap;

pub struct Cache {
    rows: HashMap<String, u32>,
}

impl Cache {
    pub fn new() -> Self {
        Self { rows: HashMap::new() }
    }

    pub fn insert(&mut self, key: &str, value: u32) {
        store(&mut self.rows, key, value + 1);
    }

    pub fn len(&self) -> usize {
        self.rows.len()
    }
}

fn store(rows: &mut HashMap<String, u32>, key: &str, value: u32) {
    rows.insert(key.to_string(), value);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inserts() {
        let mut store = Cache::new();
        store.insert("a", 1);
        assert_eq!(store.len(), 1);
    }
}
