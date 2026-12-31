<!-- section: Fixed -->

- Rust: a `#[test]` named `r#owner` no longer loses changed match-arm credit when the needless `r#` prefix made signature blanking miss the name (#21552).
- Rust: an unread macro before a later macro that spells an exit is read like the exit macro alone (#21552).