<!-- section: Fixed -->
- TypeScript: a returned `a == b` of two parameters changed to `a === b` (or
  back, or `!=` and `!==`) no longer reads `exposed` from a test that passes
  two equal values such as `f(1, 1)`. Only a pair that is loosely but not
  strictly equal, such as `1` and `"1"` or `null` and `undefined`, tells the
  versions apart (#22428).
