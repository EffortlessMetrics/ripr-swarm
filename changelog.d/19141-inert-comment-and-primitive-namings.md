<!-- section: Fixed -->
- Rust: a free function nothing calls reads "no test path" when the only
  mentions of it are a plain `//` comment or doc prose outside a code block
  (`/// See `kb()` for details`), or when its name is a primitive type name
  and the only matches are certain type positions (`fn f32()` beside
  `-> f32`, `as f32`, `Vec<f32>`). It used to read "unclear", which kept 12
  mutants that cargo-mutants reports as missed in fastrand from being named
  as gaps. A doc line below a code fence in the same comment run, a
  string, a function-pointer use and every ambiguous position still keep the answer undecided (#19141).
