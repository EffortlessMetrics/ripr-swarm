<!-- section: Fixed -->
- Rust: a test is credited when its call enters the changed branch and pins the
  text it returns, as in `return format!("{s}_{x}");` behind `if x > 100`, and
  when it pins `!(x >= 100) && flag` at the boundary. RIPR runs both versions of
  the function on the call's arguments and credits nothing when they agree.
  `if (x) > 100` now reads like `if x > 100`. (#21380)
- Rust: tests written by a project macro whose body has a closure, such as
  axum's `test!`, are seen calling the function they test. (#21380)
- Rust: `(x >= 100) && flag` is no longer credited by a test that passes
  `flag = false`, which returns `false` whatever the comparison says. (#21403)
