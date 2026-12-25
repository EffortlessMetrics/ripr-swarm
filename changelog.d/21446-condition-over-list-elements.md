<!-- section: Fixed -->
- `ripr check` now credits a boundary test of a condition over the elements of a list: `if *x > 5` in a loop that counts, collects or returns, and `.filter(|item| item.n > 5).count()`, when the test passes an element at the boundary. A condition with an `f64` part, such as `rate > 0.0 && total > 12.5`, is evaluated too. (#21446, #21321)
