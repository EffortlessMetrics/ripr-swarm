<!-- section: Fixed -->
- In the workflow from `ripr init --ci github`, a summary or inline comment
  write that GitHub refuses (its `continue-on-error` kept the job green and
  showed only a bare `HTTP 403`) now prints a `RIPR comment publish failed`
  warning that says RIPR could not write to the pull request, names the usual
  cause (a token without `pull-requests: write`) and how to stop writing
  (`RIPR_SUMMARY_COMMENT` set to `false`, `RIPR_COMMENT_MODE` kept `off`)
  (#17655).
