<!-- section: Fixed -->
- Repo exposure no longer keeps a Rust inherent or free function's
  `return_value` seam `strongly_gripped` from a proximity-only test because an
  unrelated trait method (`impl Mul for Meters`) calls another type's
  same-named function (`u64::add(..)`); such a caller cannot run the owner, so
  it no longer stands the constant-name rule down (#19631).
