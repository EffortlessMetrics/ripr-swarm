<!-- section: Fixed -->
- Rust repository grading now recognizes a direct boolean assertion that reads a mutable owner result before a later assignment. `ripr check` reads the same assertion when the later write shares its line (#17059).
