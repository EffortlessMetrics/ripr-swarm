<!-- section: Fixed -->
- A changed Rust trait default also gets no `direct_owner_call` credit
  when a test reaches a library alias of the overriding type through
  spaces around `::` (`shapes :: al :: Circle::new(3)`), a bare qualified
  self type (`<shapes::al::Circle>::new(3)`), a qualified constructor
  receiver (`shapes::al::Circle::new(3).area()`), a qualified `let`
  annotation (`let c: shapes::al::Circle = ..`, or `let c:
  shapes::Square = ..` naming the override itself), a glob re-export
  (`pub use crate::al::*;`), a chain of re-exports of any length, a glob
  import of the alias module (`use shapes::al::*;`), a re-export in a
  `mod` of the test file, or a unit test that reaches the alias module
  through `use super::*;`. The path spellings read the same with a
  leading `::` (`::shapes::al::Circle::new(3)`). A module-qualified path
  that names the real default type (`shapes::Circle::new(3)`) keeps its
  credit, even beside `use shapes::Square as Circle;` (#17315).
