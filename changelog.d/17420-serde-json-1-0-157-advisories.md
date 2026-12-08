<!-- section: Security -->
- ripr now builds against serde_json 1.0.157, which fixes RUSTSEC-2026-0650
  (stack overflow parsing a `Value` from untrusted input), RUSTSEC-2026-0649
  and RUSTSEC-2026-0659. A Rust workspace that locks serde_json 1.0.157 from
  crates.io gets the same literal `json!` and helper-wrapper credit as one
  locking 1.0.154; its `json!` macro source is unchanged (#17420).
