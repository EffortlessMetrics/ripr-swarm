<!-- section: Fixed -->
- Rust: a whole-object equality that compares only values the changed method cannot have written, such as a fresh `Bag { items: vec![20] }` against a literal, no longer reads `exposed` for a field push (#20020).
