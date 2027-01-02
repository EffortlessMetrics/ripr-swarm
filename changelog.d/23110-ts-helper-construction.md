<!-- section: Fixed -->
- TypeScript tests that build their object in a helper of the test file
  (`const model = createModel()`) are now linked to the methods they call.
  RIPR said that no test reached them. (#23110)
