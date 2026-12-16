<!-- section: Fixed -->
- A Rust return-value change no longer reads `exposed` from a test whose only
  call cannot tell the versions apart (`assert_eq!(scale(0), 0)` for `n * 2`
  to `n * 3`) just because a comment, an assertion message or a `println!`
  string in that test also names the function. Such a finding reads
  `weakly_exposed` again; a test whose input does separate the versions keeps
  `exposed` (#17956).
