<!-- section: Fixed -->
- TypeScript preview: the rows of a tagged-template table (`` it.each`..` ``) and
  of a `describe.each` table now count as tests. The first was reported as no
  test at all, and a row that already held the boundary value was asked for
  again (#21890).
