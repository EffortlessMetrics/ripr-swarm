<!-- section: Fixed -->
- Rust: a test on which the old and the new version of an integer function return the same value no longer reads `exposed` when the function has a `let`, an early `return` or a loop. RIPR now runs such a body statement by statement (#21486).
