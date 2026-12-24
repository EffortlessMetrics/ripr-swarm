<!-- section: Fixed -->
- Rust: an assertion that folds the owner's value through a closed literal
  fold (`over(q) as u32 * (1 - 1)`, a `let` or `const` bound to `1 - 1`,
  `.pow(1 - 1)`) no longer reads `exposed`, since the asserted value is the
  same on both versions and observes no boundary (#19988).
