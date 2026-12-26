<!-- section: Fixed -->
- `ripr check` now credits `assert!(price(50) == 3)` as a boundary test of a changed Rust condition, as it already credits `assert_eq!(price(50), 3)`. Both fail in exactly the same cases. (#21408)
