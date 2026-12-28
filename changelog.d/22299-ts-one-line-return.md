<!-- section: Fixed -->
- TypeScript preview: a test at an input where the two versions of a changed
  comparison return different values, and only the new one returns the expected
  value, is credited when no argument spells the
  boundary (`n * 2 > 50` called with 25, `n > 50` to `n > 40` called with 45). A
  function written on one line that returns such a comparison no longer reads
  `exposed` for an input on which both versions agree (#22299).
