<!-- section: Fixed -->
- TypeScript/JavaScript: a test at the boundary of a guard written on one line
  (`if (n >= 50) { return n - 5; }`) is credited like the same guard over
  several lines (#23388). A guard that only calls something
  (`if (n > 50) { warn(n); }`) still earns no credit.
