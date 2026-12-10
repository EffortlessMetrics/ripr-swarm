<!-- section: Fixed -->
- `ripr-check` Action: the analysis cache is now restored before the check
  and saved after it only when the check changed the cache directory, so a
  ripr that keeps no cache (the Action's default 0.10.0) or stops before
  writing one no longer adds an `actions/cache` "Path Validation Error"
  warning to every run, and an unchanged prefix-restored cache is not
  uploaded again under the new commit's key. The adoption guide now says to
  pin the Action by commit SHA until a release tag carries it (#18041).
