<!-- section: Fixed -->
- Rust checks no longer report a vector write as exposed when the expected side is a block, `if` or `match` expression that builds its value with the same changed method, such as `assert_eq!(c.items, { make_bag(20).items })` (#18413).
