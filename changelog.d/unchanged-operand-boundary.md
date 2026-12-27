<!-- section: Fixed -->
- `ripr check` no longer reads a changed Rust condition as noticed because a test input equals a literal of another condition that the edit left alone. After `c == 'a' && n >= 5` becomes `c == 'a' && n > 5`, `f('a', 9)` no longer counts as a boundary test, and `f('a', 5)` still does (#21176).
