<!-- section: Fixed -->
- `ripr check` no longer reads `exposed` for a TypeScript or JavaScript change on a line after an early `if (...) return` or `if (...) throw` when every related test call passes literal inputs that take that early exit, so the changed line never runs under the tests (#17978).
