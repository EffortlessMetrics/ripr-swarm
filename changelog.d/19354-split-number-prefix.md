<!-- section: Fixed -->
- TypeScript analysis now recognizes a test that checks a local value
  from `pick<number>(2)` when a line break separates the call name,
  the type argument or the opening parenthesis (#19354).
