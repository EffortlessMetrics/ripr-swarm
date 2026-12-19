<!-- section: Internal / CI -->

- The history-sync continuity witness now accepts an admitted base that is an
  ancestor of live `main`, instead of requiring `main` to stay on that exact
  commit from admission until the terminal result about an hour later. The
  tested merge must still have parents `[admitted base, head]`, and a `main`
  that no longer contains the admitted base still refuses. Commits that land
  during the run are not in the hosted-tested tree (#19479).
  A new local pre-landing check, `history_sync_landing.py`, builds live `main`
  merged with the qualified head in a scratch worktree and refuses the landing
  unless the workspace compiles and the golden and architecture gates pass.
  Its `guard` mode is the read made right before the merge: live `main` must
  be the judged commit, or at most 10 commits past it with no conflict.
