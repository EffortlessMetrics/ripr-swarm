<!-- section: Fixed -->
- `ripr check` now says why nothing was checked when only Python or
  TypeScript test files changed, or when a Rust edit stayed inside an inline
  `#[cfg(test)]` module or `#[test]` function: the run carries the
  `evidence_only_change` disclosure naming those files. The disclosure is kept
  only when every changed language's files are test code, so a test edit in
  one language beside a production edit in another, or beside a deleted source
  file, no longer reads as "only tests changed" (#18053, #18055).
