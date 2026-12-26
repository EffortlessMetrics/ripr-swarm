<!-- section: Fixed -->
- TypeScript analysis now recognizes a boundary check on a local such as
  `const r = pick<number>(2 as number)` when the generic call has one
  argument and the test checks the unchanged result (#19354).
