<!-- section: Fixed -->
- TypeScript and JavaScript analysis recognizes a boundary test that stores
  `(pick(2))` or `(pick)(2)` in a local and checks its value. The test
  could previously be asked to add the check it already made (#19354).
