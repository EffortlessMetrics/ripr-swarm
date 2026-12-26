<!-- section: Fixed -->
- TypeScript preview no longer reads a changed boundary as `exposed` when the
  test's object argument overwrites the boundary value with a later spread,
  computed key, accessor or duplicate field, as in
  `pick({ n: 4, ...overrides })` (#20808).
