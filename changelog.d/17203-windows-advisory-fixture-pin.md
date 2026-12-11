<!-- section: Internal / CI -->
- The nightly Windows Advisory fixture-producer check now names the test
  titles that moved and the counts it observed when the VS Code suites and its
  pinned list disagree. A repository test compares that pinned list with the
  test calls in the two suite sources, so a test that is added, renamed or
  removed shows up in the pull request that causes it. Titles built from loop
  values are matched by pattern, so a changed loop value is still caught only
  by the nightly lane (#17203).
