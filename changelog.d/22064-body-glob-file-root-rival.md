<!-- section: Fixed -->
- Rust: an integration test that glob-imports the library inside the test body
  is credited for calling the library owner even when the test file also
  declares a same-named decoy function at the file root. (#22064)