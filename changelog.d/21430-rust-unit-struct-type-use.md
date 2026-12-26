<!-- section: Fixed -->
- Rust: a test that calls a method on a struct without fields (`assert_eq!(Request.provide(1), 8)`) keeps its credit when other code names that struct as a type or a value (`r: &Request`, `-> Request`, `Vec<Request>`); it read `reachable_unrevealed` with "linked by name only" (#21430).
