<!-- section: Fixed -->
- The generated workflow's job summary and the CI docs now say that an
  uploaded diff SARIF makes GitHub code scanning post each finding on a
  changed line as a pull request review comment, including findings ripr
  could not judge, whatever `RIPR_COMMENT_MODE` says, and that
  `RIPR_UPLOAD_SARIF: "false"` stops them (#17422).
