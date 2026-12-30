<!-- section: Fixed -->
- Gitignored coverage reports (`coverage/`, `lcov-report/`, `htmlcov/`,
  `.nyc_output/`) and per-target build output such as `dist-node/` no longer get
  `git add -f` advice. They also no longer stop a bare `ripr check` on a clean
  base branch from analyzing the last commit. (#20453)
