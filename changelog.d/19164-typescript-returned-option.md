<!-- section: Fixed -->
- TypeScript preview no longer credits direct promise or iterator comparisons
  for a changed option fallback. A check on a computed fallback also
  loses credit if the expected literal matches neither result (#19164).
