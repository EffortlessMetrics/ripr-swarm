<!-- section: Internal / CI -->
- The manual `Focused Tests` workflow runs as two jobs, library unit tests
  and binary plus integration tests, with a `legs` input to run one side and a
  result job that fails when no test was selected. A single job for `ripr`
  with `all()` had stopped fitting its 50 minute step on a cold build
  (#19693).
