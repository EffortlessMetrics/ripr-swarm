use std::collections::HashMap;

pub fn padded(words: &[&str]) -> usize {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for word in words {
        *counts.entry(word).or_insert(0) += 1;
    }
    counts.len() + 2
}
