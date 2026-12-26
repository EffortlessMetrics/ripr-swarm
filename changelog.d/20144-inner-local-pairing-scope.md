<!-- section: Fixed -->
- Rust: a boundary check no longer reads `exposed` through an assertion on an
  inner same-named local that the test wrote to, or whose block closes on a
  line shared with other code (`} else {`), and a discriminating assertion in
  a sibling block opened on the closing line keeps its credit (#20144).
