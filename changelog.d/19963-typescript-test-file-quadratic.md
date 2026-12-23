<!-- section: Fixed -->
- TypeScript: extracting tests from a large test file no longer grows quadratically with the number of top-level statements. The conditional-credit walk probed every later statement for assertions once per statement, and now does so only after an early-return or environment guard. A check on a test file with 20,000 tests dropped from 54 s to 13 s in a debug build (#19963).
