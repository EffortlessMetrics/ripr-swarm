<!-- section: Fixed -->
- The editor no longer shows the same finding as Information when a file is
  opened or saved and as Warning after `ripr.refresh`. Finding severity no
  longer depends on whether the repo-wide seam inventory ran, because the
  diff-scoped findings are complete either way; any other limitation still
  lowers it (#17338).
