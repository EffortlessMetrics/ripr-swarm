<!-- section: Fixed -->
- `repo-sarif` and `repo-sarif-compact` now report a seam-limit cut
  (`RIPR_REPO_EXPOSURE_SEAM_LIMIT`) in standard SARIF fields, not only in
  ripr's own run properties. The run declares a `repo_seam_limit_applied`
  notification, and its invocation carries a warning that names how many
  seams were analyzed out of the total and how to analyze the rest, so a
  code-scanning consumer can tell a cut result set from a complete one
  (#17411).
