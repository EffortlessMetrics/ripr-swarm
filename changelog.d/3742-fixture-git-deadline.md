<!-- section: Internal / CI -->
- Fixture `git` setup tolerates a heavily loaded host: the per-invocation
  deadline is 120 seconds, and a timed-out `add` is retried once after
  clearing the stale `index.lock` its terminated process can leave (fixture
  repositories have a single writer). The LSP flat-Python watch test's
  four-combination deadline is raised to match, layered on its stage trace.
  A starved parallel build no longer fails an unrelated fixture test (#3742).
