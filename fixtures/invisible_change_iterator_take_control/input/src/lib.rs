pub fn first_items(items: &[i32]) -> Vec<i32> {
    items.iter().copied().take(3).collect()
}
