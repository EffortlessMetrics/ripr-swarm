<!-- section: Fixed -->
- Rust match-arm selection now reads a `match *k` scrutinee over a `k: &Kind`
  parameter (call argument exactly `&<expr>`) and a `match &k` scrutinee over
  a by-value `k: Kind` parameter like a plain `match k`, so a test-side
  constant named like the variant (`f(&Beta)` with
  `const Beta: Kind = Kind::Alpha;`) no longer credits the changed arm as
  `exposed` through the variant-name token. An argument that is not exactly
  `&<expr>` is unreadable for the deref form (#19663).
