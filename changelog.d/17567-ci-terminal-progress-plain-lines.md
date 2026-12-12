<!-- section: Fixed -->
- Progress on stderr is written as plain lines, as on a pipe, when `TERM=dumb`
  or a CI system is detected (`CI` or `TF_BUILD` set), so a CI job that runs
  `ripr` under a pseudo-terminal no longer logs one long line of repeated
  carriage-return redraws (#17567).
