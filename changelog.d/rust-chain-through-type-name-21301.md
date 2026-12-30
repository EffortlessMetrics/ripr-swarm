<!-- section: Fixed -->
- Rust: a test that calls `Type::new(..)` or `Type::parse(..)` is seen reaching
  the private functions behind it, also from `mod tests { use super::*; }`,
  through a re-export and for a type with parameters. A private associated
  function called as `Self::name(..)`, or a private method called on a value its caller
  builds, is seen being called. Where only the type's name links the
  test to the function, the line reads "cannot tell" at best. (#21301)
