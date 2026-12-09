<!-- section: Fixed -->
- The `ripr-check` Action no longer adds an `actions/cache` "Path Validation
  Error" warning to every run when the installed ripr writes no analysis
  cache, as with its pinned default 0.10.0. The cache is now restored before
  the check and saved after it only when ripr left cache entries and the
  restore was not an exact hit. The CI adoption guide also says which tags
  carry the Action (v0.11.0 on, or a commit SHA) (#18041).
