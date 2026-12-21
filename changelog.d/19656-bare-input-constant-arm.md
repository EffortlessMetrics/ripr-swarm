<!-- section: Fixed -->
- Rust match-arm selection no longer reads a bare CamelCase test input that
  is a constant (`reason(Zero)` with `const Zero: Option<u32> = Some(0);`)
  as an enum variant, so it no longer rules out the arm the constant takes
  and credits a later arm as `exposed`; a variant-named constant brought in by
  a module glob is not read as the variant either. Inputs that name a real
  variant (`None`, a `Beta` imported with `use demo::Kind::*`) keep their
  readings (#19656).
