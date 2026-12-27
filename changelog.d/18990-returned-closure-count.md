<!-- section: Fixed -->
- TypeScript now recognizes a Vitest spy count after two calls to the same
  memoizing wrapper. When that check is missing, guidance asks about the
  callback count and leaves the wrapper’s private flag alone (#18990).
