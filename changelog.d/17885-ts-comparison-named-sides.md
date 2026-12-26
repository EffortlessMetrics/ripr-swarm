<!-- section: Fixed -->
- TypeScript and JavaScript: changing `value <= threshold` to
  `value < threshold` inside a larger returned expression no longer reads
  `exposed` when every tested call gives both versions the same answer. The
  check now also covers a bound held in a parameter or a module constant, a
  number written on the left, an arrow function's body and code without
  semicolons. It reads the rows of an inline `it.each` table and methods
  called on an instance the test builds, and it no longer stops at a
  `describe` titled with the function's own name. The finding names the case
  to add (#17885).
