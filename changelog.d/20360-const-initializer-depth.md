<!-- section: Fixed -->
- Rust: a changed constant whose initializer is deeply nested or one very long operator chain (thousands of `!`, parentheses, `+` terms or nested calls) no longer ends `ripr check` with a stack overflow. The constant reader now treats an expression nested more than 256 levels as unreadable and keeps its usual abstention (#20360).
