<!-- section: Fixed -->
- TypeScript: a changed comparison in a `return` no longer reads as `exposed`
  just because the function defaults a parameter with an opening
  `if (x == null) { ... }` guard. When every asserted call passes a literal for
  that parameter and none of them separates the old and new expression, the
  finding reads `weakly_exposed` and asks for the boundary case (#18981).
