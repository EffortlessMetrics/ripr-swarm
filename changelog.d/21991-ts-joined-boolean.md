<!-- section: Fixed -->
- TypeScript preview: exact comparisons joined under a boolean wrapper, such as
  `expect(Boolean(get(1) === 2 && get(2) === 3)).toBe(true)`, `!!(...)`,
  `!(a !== 1 || b !== 2)` or `a && b ? true : false`, are credited again
  instead of being called a smoke check. A check like
  `expect(Boolean(get(1) === 2)).toBe(true)` is no longer credited when ripr
  can show that it passes on both versions (#21991).
