<!-- section: Fixed -->
- TypeScript preview: `expect(Boolean(get(1) === 2 && get(2) === 3)).toBe(true)`
  is credited again like the same comparisons without `Boolean(...)`. The same
  holds for `!!(...)`, `!(a !== 1 || b !== 2)` and `a && b ? true : false`, as
  long as every joined comparison names an exact value (#21991).
