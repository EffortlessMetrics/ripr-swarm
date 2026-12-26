<!-- section: Fixed -->
- `ripr check` now credits a correct boundary test when another part of the condition reads an enum, a struct field, a `bool`, a length or an `Option`, as in `kind == Kind::Paid && total > 50`. A test such as `f(&Point { a: 0, n: 50 })`, which `a > 0 && n > 50` answers alike before and after the edit, no longer reads `exposed`. (#21394)
