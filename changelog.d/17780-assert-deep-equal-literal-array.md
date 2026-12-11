<!-- section: Fixed -->
- JavaScript and TypeScript: `assert.deepEqual(actual, [0, 1, 2])` and
  `assert.deepStrictEqual` (node:assert and chai) with an all-literal array
  or nested literal object are read as a fixed expected value. ripr said
  the test "compares against a variable or computed value, not a literal"
  and advised replacing a literal with a literal (#17780).
