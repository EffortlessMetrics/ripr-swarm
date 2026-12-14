<!-- section: Internal / CI -->
- `goldens check` now reads a golden wording migration table, so a
  human-wording change can land while queued fixture PRs still pin the old
  wording. Each entry maps exact old text to new text on non-JSON surfaces, and
  any other difference is still drift (#19434).
