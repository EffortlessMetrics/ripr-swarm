<!-- section: Fixed -->
- TypeScript: a test calling `f("a")` now notices an appended
  `.replace(/ab/g, "X")` after a `(s + "b")` base, because the join completes
  `ab` for any input ending in `a`. An input such as `"A"` or `"a-"`, which
  never forms `ab`, still reads as not noticing the change (#20047).
