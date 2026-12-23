<!-- section: Fixed -->
- Rust: a changed float literal is no longer read as `exposed` through the
  token match because a test pins a different float that shares a run of digits with it
  (`100.0` changed to `100.5`, pinned `100.25`). A digit run found inside a
  float literal of the assertion confirms only when that literal equals a
  number the changed or removed expression spells, compared by value, so `100.5f64`
  and `100.50` still pin `100.5` (#20083).
