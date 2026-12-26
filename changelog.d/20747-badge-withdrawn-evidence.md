<!-- section: Fixed -->
- Creating an unrelated file in the workspace while a repository run is in
  progress no longer discards the run's evidence. When a file ripr read does
  change during the run, `repo-exposure-json`, `repo-exposure-md`, `repo-sarif`
  and `ripr pilot` now report limited evidence and the repo badge refuses to
  render. Before, the badge showed a green `0`. (#20747)
