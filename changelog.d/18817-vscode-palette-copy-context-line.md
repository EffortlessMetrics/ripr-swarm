<!-- section: Fixed -->
- VS Code: `ripr: Inspect Test Gap - Copy Context` run from the Command
  Palette no longer fails with "ripr context failed" on a changed line that
  holds two findings (a changed comparison in a `return` is a `predicate` and
  a `return_value` finding). It copies the finding under the cursor, asks
  which one when the line has several, and when the findings are hidden by the
  actionable profile says so and offers to show them (#18817).
