<!-- section: Fixed -->
- A Rust finding limited by an untraced helper path no longer says "Tests
  through the public API cannot close this static-analysis limitation" when
  the test that reaches
  the entry point lives in the changed function's own file. The next step
  and the agent `stop=` line now say a test there that calls the function
  directly is one ripr can read, and still state that the limitation does
  not establish a missing test (#18998).
