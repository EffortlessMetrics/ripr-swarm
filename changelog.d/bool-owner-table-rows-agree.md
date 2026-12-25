<!-- section: Fixed -->
- `ripr check` no longer reads a changed `bool` function as noticed when a table test, a loop or `assert!(f(9) == false)` calls it only at inputs where the old and new code agree. One row that reaches a difference keeps the credit (#21148).
