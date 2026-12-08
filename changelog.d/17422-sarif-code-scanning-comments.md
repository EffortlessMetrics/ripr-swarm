<!-- section: Changed -->
- The generated workflow no longer uploads findings ripr could not judge
  (`infection_unknown`, `propagation_unknown`, `static_unknown`) to GitHub
  code scanning, so a pull request gets a code-scanning review comment only
  for judged findings. The uploaded file records the count it left out
  (`ripr_omitted_unjudged_findings`); the findings stay in the check JSON and
  the `ripr-reports` artifact. The job summary and CI docs now also say that
  the uploaded SARIF, not `RIPR_COMMENT_MODE`, is what puts these comments on
  the pull request, and that `RIPR_UPLOAD_SARIF: "false"` stops them (#17422).
