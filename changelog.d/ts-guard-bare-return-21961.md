<!-- section: Fixed -->
- TypeScript and JavaScript: a bare `return` without a semicolon ends its statement at the line break, so `if (!opts) return` is read as the early exit it is. A test that only leaves through it no longer reads `exposed` for a change further down (#21961).
