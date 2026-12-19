<!-- section: Fixed -->
- Rust: a change to a free function that shares its name with an associated
  function (`fn kb` beside `ByteSize::kb`) reads "no test path" when the
  tests only call the associated one. It used to read "unclear" with "ripr
  cannot tell which `kb` a test calls", which kept 46 mutants that
  cargo-mutants reports as missed in bytesize from being named as gaps (#18921).
