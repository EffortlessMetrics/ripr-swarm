<!-- section: Fixed -->
- Python: an earlier `if X: return` next to an enclosing `if` now keeps the inputs it catches out of that later arm, so a change inside `if score >= 70:` no longer reads `exposed` when the only test input that satisfies it (95) already returned at `if score >= 90:` (#17848).
