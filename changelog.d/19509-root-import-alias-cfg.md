<!-- section: Fixed -->
- A Rust test file that imports the workspace crate under another name
  (`use chan as sut; use sut::sender;`), or whose rename of a factory is
  dropped from every test build (`#[cfg(not(test))] use chan::alt::make_rx as
  sender;` beside `#[cfg(test)] use chan::sender;`), now has its receiver typed
  from the workspace factory again instead of losing the relation. A rename
  through the alias, a foreign crate under an alias, or an import under a
  feature or target condition ripr cannot settle still withholds it (#19509).
