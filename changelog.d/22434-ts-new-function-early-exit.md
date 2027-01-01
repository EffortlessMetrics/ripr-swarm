<!-- section: Fixed -->
- TypeScript: in a function the change adds, a last `return` that every
  related test call leaves before, at an earlier `if (...) return`, no
  longer reads `exposed` from an exact assertion on those calls. A guard
  such as `s.includes("?")` is also read now; the `?` in its string was
  taken for a ternary (#22434).
