<!-- section: Fixed -->
- A body import of another crate's function that carries an attribute
  (`#[cfg(test)] use pricing::discount;`) is read like the plain
  import: it no longer keeps the test related to a same-named workspace
  function (#16078).
