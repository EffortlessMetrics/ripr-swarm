<!-- section: Security -->
- `ripr reports ci-summary` and the editor hover no longer let a backtick in
  repository-controlled text (a file path, test name, title, command, branch
  name or changed expression) close its inline code span. A backslash does not
  escape a backtick inside a Markdown code span, so such a value could render
  a live link or image in `$GITHUB_STEP_SUMMARY` or the hover; each value now
  takes a fence longer than its own backtick runs (#17514).
