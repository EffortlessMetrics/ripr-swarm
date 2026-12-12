<!-- section: Fixed -->
- The pull request summary comment showed a changed comparison such as
  `amount >= discount_threshold` as `amount )= discount_threshold`. The
  changed-code cell now keeps `<` and `>`, which GitHub shows literally inside
  a code span; a backtick or `|` there is still replaced (#18748).
