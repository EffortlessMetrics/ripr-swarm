<!-- section: Fixed -->
- Rust: a new function that no test calls now gets a guided repair start when
  the tests next to it use a macro defined in their own file, such as
  strsim-rs's `assert_delta!`. ripr reads that macro's definition; a macro from
  another file or crate, or one built on such a macro, still leaves the answer
  open (#17339).
