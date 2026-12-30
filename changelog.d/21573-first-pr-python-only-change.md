<!-- section: Fixed -->
- `ripr first-pr` in a Rust repository that also enables Python or TypeScript
  now reads a pull request that changes only that code. It said "no actionable
  gap" beside an open Python gap, because it read the Rust files alone. When
  both change, a no-action result says which code it did not read (#21573).
