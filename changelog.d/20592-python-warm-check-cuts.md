<!-- section: Fixed -->
- `ripr check` on a large Python project is faster, with the same findings. The
  changed files are now classified side by side on the available cores, the
  scan for methods replaced at run time reads only the imports of changed
  files, and several reads that were repeated for every changed line, method
  or test are done once. On four cores a warm check of eight pandas commits
  goes from about 23.5 s to 11 s, and of eight sympy commits from about 21 s to
  9 s (#20592).
