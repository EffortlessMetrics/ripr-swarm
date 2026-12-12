<!-- section: Internal / CI -->
- `cargo xtask check-public-api` now requires every entry in
  `policy/public_api.txt` to carry a `# stable` or `# unstable` tag, and a new
  public item without a classification fails by name. Only the crate-root
  integration surface `docs/SEMVER.md` already endorses (35 entries) is
  `# stable`; everything else is `# unstable`, and its narrowing or promotion
  is tracked in #19053. `docs/SEMVER.md` records the classification
  rule, the unendorsed root re-exports, and the disclosed collector blind
  spots (#18004).
