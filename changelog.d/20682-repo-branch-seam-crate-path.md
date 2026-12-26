<!-- section: Fixed -->
- Rust: the repo view that `ripr repair` and `ripr pilot` read no longer calls
  a value returned in one `if` branch `strongly_gripped` when the only test
  takes the other branch through the package's own path
  (`app::cut(100)`) or with a `true` or `false` argument. A call that takes
  the branch keeps `strongly_gripped`, and so does such a call of a function
  that calls itself (#20682).
