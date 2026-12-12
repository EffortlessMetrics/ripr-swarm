<!-- section: Fixed -->
- A Rust inherent method whose only test is a doc example no longer reads
  `no_static_path`. A runnable doc example in the library's `src/lib.rs` that
  imports the method's type from the library (`use crate_name::Type;`), binds
  a value of that type and calls `value.method(..)` now relates to the method
  as `direct_owner_call`, so reach reads `yes`. A call on a value of another
  type, a method name used only in prose or a comment, a renamed or local type,
  an `ignore`/`no_run`/`compile_fail`/`should_panic` fence, and a method name
  that another workspace function shares still relate nothing. Whether the
  example's assertion discriminates the change is still decided by the existing
  oracle rules: the minimal case reads `weakly_exposed` (#17427).
