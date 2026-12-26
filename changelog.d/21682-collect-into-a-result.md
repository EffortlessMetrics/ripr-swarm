<!-- section: Fixed -->
- Rust: a changed line in a function that collects into a `Result` or an `Option`, or returns a `Box<dyn Error>`, no longer reads `exposed` when every related test passes on both versions (#21682).
