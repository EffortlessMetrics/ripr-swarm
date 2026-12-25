<!-- section: Fixed -->
- TypeScript: a `===` or `!==` boundary is now met only by a test argument of
  the same numeric kind as the literal, so a `number` input no longer counts
  for a `bigint` boundary or the reverse (#19508, #19919).
