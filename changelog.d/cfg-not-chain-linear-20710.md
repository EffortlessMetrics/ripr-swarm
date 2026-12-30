<!-- section: Fixed -->
- Rust: a nested `#[cfg(not(not(...)))]` (or the same chain inside `cfg_attr`) no longer stalls `ripr check`. Each `not` read its operand twice, so the work doubled per level and a 34-deep chain in any workspace file, changed or not, ran until the analysis timeout. The chain now reads in linear work with the same result (#20710).
