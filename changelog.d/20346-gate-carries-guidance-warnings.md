<!-- section: Fixed -->
- `ripr gate check` and `gate evaluate` no longer read `pass` when the
  review-comments guidance says changed Python, TypeScript or JavaScript files
  were left out. That warning is now carried into the decision's `warnings`, the
  status reads `advisory` unless something blocks or is acknowledged, and
  `ripr baseline create` repeats it. Which findings block and the exit codes are
  unchanged (#20346).
