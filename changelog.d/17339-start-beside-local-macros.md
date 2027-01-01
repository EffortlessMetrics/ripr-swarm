<!-- section: Fixed -->
- Rust: a new function that no test calls now gets a guided repair start when
  the tests next to it use a macro ripr can read in full, such as strsim-rs's
  `assert_delta!` in the same file or indexmap's own `indexset!` from
  `src/macros.rs`. A macro from another crate, or one that can build a call
  ripr cannot see, still leaves the answer open (#17339, #21279).
