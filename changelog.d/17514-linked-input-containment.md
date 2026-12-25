<!-- section: Security -->
- A link committed in a repository no longer makes `ripr` print a file from
  outside the project or create one there. `reports ci-summary` does not read a
  report that is a link or resolves outside the root, and names it with the
  reason; `gate evaluate` does not read a relative `--exception-policy` or
  `--acknowledgements` path that resolves outside the root, and a ledger parse
  error gives the message, line and column without quoting the file; `init`
  refuses, writing nothing, when a target's parent directory resolves outside
  the root. Links that stay inside the project keep working for `init` and the
  gate ledgers (#17514).
