<!-- section: Changed -->
- When `ripr check` follows the expected value of a Rust assertion, it
  indexes `const` and `static` declarations once per separate test file.
  Other assertions and changed lines share that lookup (#13577).
