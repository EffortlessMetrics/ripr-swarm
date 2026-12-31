<!-- section: Fixed -->
- TypeScript preview: a test that sorts or reverses the result itself, as
  `expect(ids(rows).sort()).toEqual([1, 2])`, no longer makes a change of the
  order read `exposed`. One that still sees another element does (#22874).
