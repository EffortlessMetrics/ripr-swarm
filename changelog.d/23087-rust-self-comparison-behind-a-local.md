<!-- section: Fixed -->
- Rust: an exact assertion no longer reads `exposed` when its expected value is the changed function's own result behind a `let`, a closure or a `format!` that adds no text (`let want = first(); assert_eq!(next(1), want)`), or when it compares only the length of a text whose change keeps the length (#23087).
