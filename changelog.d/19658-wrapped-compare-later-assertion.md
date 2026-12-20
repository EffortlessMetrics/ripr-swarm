<!-- section: Fixed -->
- Rust checks no longer credit an identically wrapped (`format!`, `.as_slice()`, `[N]`) or helper-fed `.len()` field comparison because a weak assertion follows it in the same test (`assert!(!c.items.is_empty())`, `assert!(true)`), and a later exact pin after such a comparison, or after a `format!`/`[N]` read of the field, keeps its credit (#19658).
