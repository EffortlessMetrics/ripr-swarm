<!-- section: Fixed -->
- The `ripr-check` Action no longer adds an `actions/cache` "Path Validation
  Error" warning to every run when the installed ripr writes no analysis
  cache, as with its pinned default 0.10.0. The cache is now restored before
  the check and saved after it only when the check wrote a cache file and
  the restore was not an exact hit, so entries restored from an earlier
  commit that the check left untouched are no longer stored again under
  each new commit (#18041).
