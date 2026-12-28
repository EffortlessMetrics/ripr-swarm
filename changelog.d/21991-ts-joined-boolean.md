<!-- section: Fixed -->
- TypeScript preview: a check written as `expect(Boolean(get(1) === 2)).toBe(true)`
  now gets the verdict of the comparison inside. It was credited even when that
  comparison holds on both versions. Two exact comparisons joined with `&&`
  under `Boolean(...)`, `!!(...)`, `!(a !== 1 || b !== 2)` or
  `a && b ? true : false` had lost their credit and get it back (#21991).
