<!-- section: Fixed -->
- `ripr check` no longer reads a Rust condition as noticed because a test input is at the limit of a different value than before. After `p.b > 5` becomes `p.a > 5`, `Point { a: 5, b: 5 }` gives the same answer either way and no longer counts, and `Point { a: 5, b: 9 }` still does (#21230).
