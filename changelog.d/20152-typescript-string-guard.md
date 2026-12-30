<!-- section: Fixed -->
- TypeScript preview: a line behind `if (input.startsWith("data:"))` (also
  `endsWith` and `includes` with a literal argument) no longer reads `exposed`
  when every related test passes a literal string that fails the test; it
  reads `reachable_unrevealed`, and a test that enters the guard keeps
  `exposed` (#20152).
