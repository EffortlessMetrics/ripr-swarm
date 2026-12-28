<!-- section: Fixed -->
- TypeScript repair packets now suggest `toEqual(expected)` for boundary calls
  when a sibling related test reads the owner result as a structure, even if
  the target test itself compares a wrapped primitive with `toBe` (#22328).