<!-- section: Fixed -->
- `ripr gate check` and `gate evaluate` no longer read `pass` when the
  review-comments guidance says it does not cover the whole change. Python,
  TypeScript or JavaScript files left out, and a working tree that differs from
  (or could not be compared with) the head commit, are now carried into the
  decision's `warnings`, the status reads `advisory` unless something blocks or
  is acknowledged, and `ripr baseline create` repeats the warning. Which
  findings block and the exit codes are unchanged (#20346, #20354).
