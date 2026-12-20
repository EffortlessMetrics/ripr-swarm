<!-- section: Fixed -->
- A Rust clamp over a value built from a module-level integer constant, such as `(BASE_MS * 2u64.pow(attempt)).min(5_000)`, reads `exposed` again when a test asserts an input that reaches the clamp. It had read `weakly_exposed` and asked for a test that was already there, while the same code written with the literal read `exposed` (#19662).
