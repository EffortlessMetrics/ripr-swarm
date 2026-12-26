<!-- section: Fixed -->
- Rust: `check` no longer says "a related test already reaches the boundary input ... weak check; write it as an exact-value assertion" when the test that supplied the boundary value is not the one holding the weak assertion. That finding now gets the generic boundary-test Next step; classification is unchanged (#10671).
