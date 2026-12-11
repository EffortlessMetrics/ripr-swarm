<!-- section: Changed -->
- A changed Rust `match` arm whose input is computed inside its owner from the
  owner's own input (a tuple of `parse()` results, an iterator's `next()`),
  whose value reaches the owner's returned result, beside an exact assertion
  on the owner, is named `rust_computed_arm_input` instead of a test-side gap.
  It stays `weakly_exposed` and `verify=` still refuses, but `ripr check
  --format agent` prints one record per arm and a `stop=` saying ripr cannot
  tell statically which arm a test selects and that further tests will not
  change that result, instead of a `missing=` row. An arm whose value is only
  logged or stored, and a scrutinee built from literals alone, keep their
  ordinary gap. The name also needs the exact assertion to be on the owner call's own
  result and the arm's pattern to be unchanged apart from binding names (or the
  arm to be new); a narrowed or widened pattern such as `Ok(0) | Err(_)` ->
  `Err(_)` keeps its ordinary gap, because the discriminating input no longer
  takes the arm. An assertion on a value derived from the call
  (`owner(..).len()`), a local bound only from literals (or a name reused for one), an arm that
  panics or leaves a loop, a `match` inside a closure, and a diff that also changes the match
  input or a binding before it keep their ordinary gap
  (#15320).
