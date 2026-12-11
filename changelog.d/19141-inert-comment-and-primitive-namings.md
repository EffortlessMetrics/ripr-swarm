<!-- section: Fixed -->
- Rust: a free function nothing calls reads "no test path" when the only
  mentions of it are a plain `//` comment or doc prose outside a code block
  (`/// See `kb()` for details`), or when its name is a primitive type name
  and the only matches are type annotations (`fn f32()` beside `-> f32`). It
  used to read "unclear", which kept 12 mutants that cargo-mutants reports as
  missed in fastrand from being named as gaps. A doctest, a string and a
  function-pointer use still keep the answer undecided (#19141).
