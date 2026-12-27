<!-- section: Docs -->
- The preview-language guide now says that `repo-sarif` does not yet record the
  TypeScript or Python diff-first limitation, how Python test files must be
  named, what a static limit does to a finding's class, and which short labels
  the default screen prints (#20326)
- The Bun UB runbook uses `ripr doctor --verbose`, which prints the profile line
  it tells you to look for, and lists the
  `rust_ungripped_ts_missing_external_oracle` state (#20326)
- The mutation-operator matrix matches current TypeScript results for
  default-parameter and module-constant changes, and says how results differ
  for imported constants and narrower test shapes. Its Python note says which
  return and assertion shapes let a module constant read `exposed` (#20326)
