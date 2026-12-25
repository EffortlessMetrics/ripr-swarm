<!-- section: Fixed -->
- Very long Rust tests are analyzed much faster (4,000 `let` lines took about 48 seconds). Several checks read the whole test again for every local or assertion, so the time grew with the square of the test's length; they now read it once. Findings are unchanged (#17514).
