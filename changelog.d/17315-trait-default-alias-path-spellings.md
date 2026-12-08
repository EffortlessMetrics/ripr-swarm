<!-- section: Fixed -->
- A changed Rust trait default no longer gets `direct_owner_call` credit
  from a call on a library alias of the overriding type in eight more
  spellings: spaces around `::` (`shapes :: al :: Circle::new(3)`), a bare
  qualified self type (`<shapes::al::Circle>::new(3)`), a qualified
  annotation (`let c: shapes::al::Circle = ..`, also `let c:
  shapes::Square = ..` for the override itself), a glob re-export (`pub
  use crate::al::*;`), any number of re-exports, a glob import of the
  alias module (`use shapes::al::*;`), a re-export in a `mod` of the test
  file, and a unit test reaching the module through `use super::*;`. A
  qualified constructor receiver (`shapes::al::Circle::new(3).area()`) now
  reads the same way, and a module-qualified path that names the real
  default type (`shapes::Circle::new(3)` beside `use shapes::Square as
  Circle;`) keeps its credit. Each of these also reads with a leading
  `::` (`::shapes::al::Circle::new(3)`) (#17315).
