<!-- section: Fixed -->
- A test that calls a changed function through a renaming import whose path
  settles on that function (`use crate::pricing::owner as dt;` then
  `dt(100)`) now reads as a direct call of the owner and binds its input. An
  alias of another module's same-named function, a shadowed alias, or a path
  ripr cannot place on one function (a re-export module, a dependency, a
  flat binary root's sibling file) keeps the earlier reading (#14558).
