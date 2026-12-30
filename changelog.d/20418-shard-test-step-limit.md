<!-- section: Internal / CI -->
- The required test step of a merge run may take 55 minutes instead of 40. With
  the tests divided by kind of target, the slowest of the first runs used 36, so
  a slow hosted runner could have ejected a healthy pull request (#20418).
