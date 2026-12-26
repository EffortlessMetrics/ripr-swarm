<!-- section: Fixed -->
- When nothing was analyzed and the workspace has new files Git does not
  track yet, the editor now names those files and says to run
  `git add -N <path>` and refresh, instead of advising a different analysis
  base (#20388).
