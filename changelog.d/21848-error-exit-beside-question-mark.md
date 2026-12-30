<!-- section: Fixed -->
- A new Rust `return Err(E::V);` with an exact test of that variant now reads
  `exposed` beside an exit that visibly builds another variant through `?`
  (`map_err(|_| E::Other)?`, `ok_or(E::Other)?`) or in a one-line
  `else { return Err(E::Other) }` or `match` arm. An exit that may build the
  same variant keeps it `weakly_exposed`, and so does an exit through an
  associated constant that is not seen to hold another one (#21848, #21850).
