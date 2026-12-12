<!-- section: Internal / CI -->
- Merge-ready admission now accepts a green `Focused Tests` run from an earlier
  head of the branch when the PR's own change set is the same, so updating a
  branch from main no longer forces another run. Docs files that ripr's sources
  embed now also require ripr evidence (#17709).
