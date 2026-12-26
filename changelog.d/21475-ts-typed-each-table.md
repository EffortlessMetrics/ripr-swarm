<!-- section: Fixed -->
- TypeScript: an `it.each` table written with a type (`[...] as const`, `as any[]`, `satisfies`) is read row by row like the same table without one, and so is a table of plain values (`it.each([0, 5])`). A table whose rows give the same result before and after the change no longer earns `exposed` (#21475).
