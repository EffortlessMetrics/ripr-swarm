<!-- section: Internal / CI -->
- `.github/workflows/rust-gates.yml` requires the admitted merge-group subject
  JSON to be exactly one object before validating and canonicalizing it, so
  empty or concatenated input cannot publish admission identities (#17216).
