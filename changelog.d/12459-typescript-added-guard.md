<!-- section: Fixed -->
- TypeScript: an exact test of an added guard such as
  `if (input.startsWith("data:")) { return input; }` now clears the finding.
  The test counts only when it must fail without the guard, so one that passes
  on the old code still reads `weakly_exposed` (#12459).
- TypeScript: a same-file assertion helper that reads an imported or
  destructured name is no longer read with the test's own variable of that name
  (#12459).
