<!-- section: Fixed -->
- Rust: ripr trusts `serde_json::json!` in tests without any downloaded
  package. It asked Cargo for the full dependency list, which Cargo refuses in
  a fresh clone, in a CI job that only runs ripr, and after a build that
  skipped packages for other platforms; well-tested changes then read as
  unchecked. The committed lockfile now settles the version. The property-test
  checks for proptest and bolero work after a normal build (#21290).
