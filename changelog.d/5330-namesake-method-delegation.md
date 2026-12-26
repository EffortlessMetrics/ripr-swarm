<!-- section: Fixed -->
- Rust: a changed `pub(crate)` function that a public method of the same name
  delegates to (`VersionReq::min_version` calling `eval::min_version`) is now
  related to the integration tests that call the method, including receivers
  built by a test factory such as `fn req(text: &str) -> VersionReq`, instead
  of reading `no_static_path`. The relation is reach only: it is read only when
  no other test reaches the function, and does not make a finding `exposed`
  (#5330).
