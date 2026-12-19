<!-- section: Fixed -->
- JavaScript and TypeScript: advice to add an exact-value assertion no longer
  names Jest's `toBe` / `toEqual` / `toStrictEqual` when the related test is
  written with `node:assert`, chai or AVA, which have no such calls. It now
  says to use an exact-value equality assertion from the test's own assertion
  library. Tests written with Jest-style matchers keep the matcher names
  (#17786).
