<!-- section: Fixed -->
- A Rust return change hidden behind an immutable `let` and a clamp no longer reads `exposed` when related tests assert an input where both versions agree, including when another owner line in the same diff changes too (#19793).
