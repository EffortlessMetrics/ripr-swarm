<!-- section: Fixed -->
- Rust: an exact check of an early `return Err(..)` now notices a changed number, text or `format!` in that error, compared through `Err(..)`, `.unwrap_err()` or `.unwrap_err().to_string()`. Only enum variants counted before (#21720).
