<!-- section: Fixed -->
- TypeScript: changing only the index in `.at(n)` or `?.at(n)` now reads
  `weakly_exposed` instead of `exposed` when the tests compare with loose
  literal matchers, as a bracket index edit already did (#19087, #19945).
