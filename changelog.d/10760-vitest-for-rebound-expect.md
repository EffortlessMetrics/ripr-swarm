<!-- section: Fixed -->
- TypeScript withholds Vitest `test.for` assertion credit when the callback
  assigns over its destructured context `expect` before checking the changed
  owner. The registration keeps its partial-extraction disclosure (#10760).
