<!-- section: Fixed -->
- TypeScript: an exact test of an added guard such as
  `if (input.startsWith("data:")) { return input; }` now clears the finding.
  The test counts only when it must fail without the guard, so one that passes
  on the old code still reads `weakly_exposed` (#12459).
