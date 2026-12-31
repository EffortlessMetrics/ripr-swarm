<!-- section: Fixed -->
- TypeScript: a changed or new constant (`export const LIMIT = 6`) reads
  `exposed` when a test expects its new value (`expect(LIMIT).toBe(6)`). ripr
  called that test weak and asked to pin the previous value, which would fail
  on the change. A constant that only moved, or was only exported or typed,
  keeps its reading (#23161).
