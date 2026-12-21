<!-- section: Fixed -->
- Rust: a changed `let _ = …` / `let _: T = …` statement that calls a function
  and discards the result no longer reads `static_unknown`; it reads
  `infection_unknown` with the discard reason that the bound value cannot
  infect a sink. Named `let _name = …` bindings keep their prior reading
  (#16126).