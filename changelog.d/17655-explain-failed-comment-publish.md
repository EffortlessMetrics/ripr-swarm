<!-- section: Fixed -->
- The workflow from `ripr init --ci github` now adds an
  `Explain failed RIPR comment publish` step that runs only when the summary or
  inline comment step failed (its `continue-on-error` kept the job green and
  showed only a bare `HTTP 403`): a `RIPR comment publish failed` warning says
  RIPR could not write to the pull request, names the usual cause (a token
  without `pull-requests: write`) and how to stop writing
  (`RIPR_SUMMARY_COMMENT` set to `false`, `RIPR_COMMENT_MODE` kept `off`)
  (#17655).
