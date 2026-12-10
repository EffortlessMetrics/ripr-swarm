<!-- section: Internal / CI -->
- The nightly Windows Advisory fixture-producer check now names the test
  titles that moved and the counts it observed when the VS Code suites and its
  pinned list disagree. A repository test compares that pinned list with the
  two suite sources, so the pull request that adds, renames or removes a test
  sees the mismatch before the nightly lane does (#17203).
