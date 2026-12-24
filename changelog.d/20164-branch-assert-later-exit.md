<!-- section: Fixed -->
- Rust: a bare `assert!` in an `if` branch or `match` arm on a changed condition keeps its credit when the test's `return`, `?`, `break` or `continue` cannot skip it: written after the assertion, or inside a closure or `async` block that does not hold it. Such a test reads `weakly_exposed` again instead of `reachable_unrevealed` (#20164).
