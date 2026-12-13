<!-- section: Internal / CI -->

- The history-sync continuity witness now accepts an admitted base that is an
  ancestor of live `main`, instead of requiring `main` to stay on that exact
  commit from admission until the terminal result about an hour later. The
  tested merge must still have parents `[admitted base, head]`, and a `main`
  that no longer contains the admitted base still refuses. Commits that land
  during the run are not in the hosted-tested tree (#19479).
