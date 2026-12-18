<!-- section: Fixed -->
- Rust: when a function returns one comparison and the diff moves its number (`score >= 70` to `score >= 71`), the `return_value` finding no longer reads `exposed` from a test that only checks an input both versions answer alike (`ok(71)`); it pairs at the input the move changes, as the predicate finding does (#19799).
