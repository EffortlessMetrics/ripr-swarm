<!-- section: Fixed -->
- TypeScript and JavaScript: a changed arm of a one-line conditional is now
  credited to the exact test that enters it when the function is written the
  way Prettier formats it, `(n) => (n > 3 ? n * 2 : 0)`, and when the condition
  is more than one comparison with a constant, like `s.length > 3`, `!s` or
  `a && b` (#23574).
