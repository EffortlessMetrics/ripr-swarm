<!-- section: Fixed -->
- TypeScript: a changed default of a destructured field, like `size = 'lg'` on
  its own line of a parameter or in an arrow function, is no longer credited to
  tests that all pass `size` themselves. The finding asks for a call that omits
  it (#23496).
