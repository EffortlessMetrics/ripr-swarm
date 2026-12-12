<!-- section: Fixed -->
- TypeScript: the missing check for a changed return whose expression is a
  comparison, logical or conditional expression now groups it in
  parentheses. It read `return value == minimum <= value && value <= maximum`,
  which is a different expression; it now reads
  `return value == (minimum <= value && value <= maximum)`. Findings and their
  classes are unchanged (#18993).
