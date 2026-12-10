<!-- section: Internal / CI -->
- `cargo xtask check-public-api` now requires every entry in
  `policy/public_api.txt` to carry a `# stable` or `# unstable` tag, and a new
  public item without a classification fails by name. Only items covered by an
  owner/contract note are `# stable`; everything else is `# unstable` and its
  narrowing is tracked separately. `docs/SEMVER.md` records the classification
  rule, the unendorsed root re-exports, and the disclosed collector blind
  spots (#18004).
