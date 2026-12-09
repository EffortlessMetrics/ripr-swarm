<!-- section: Changed -->
- In a GitHub Actions pull-request job, a bare `ripr check` whose default base
  is not the branch the pull request merges into (for example a pull request
  into `develop` while `origin/HEAD` is `main`) now says so on stderr and names
  `ripr check --base origin/<branch>`, because the default diff can include
  commits that are not in the pull request. When no default base resolves, the
  refusal names `git fetch origin <branch>`. The default base itself is
  unchanged (#17756).
