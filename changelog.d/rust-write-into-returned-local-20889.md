<!-- section: Fixed -->
- Rust: a changed `write!(out, ..)` or `writeln!(out, ..)` into a local that the
  function returns is no longer reported as a gap when a test pins the whole
  result with `assert_eq!`. ripr does not follow the written text, so it reads
  `static_unknown`, as `out.push_str(..)` already does. (#20889)
