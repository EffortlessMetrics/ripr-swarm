<!-- section: Fixed -->
- Code-scanning alerts from ripr's SARIF quote changed code that contains a
  backtick as one code span. A changed line such as
  ``format!("couldn't parse `{value}`")`` no longer renders as broken code
  fragments in the pull request comment GitHub posts (#18960).
