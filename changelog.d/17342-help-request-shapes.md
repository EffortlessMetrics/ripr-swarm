<!-- section: Fixed -->
- Help requests in the wrong shape now name the route that works.
  `ripr help check extra` used to print check's help and exit 0, dropping
  `extra`; it now exits 2 and says the path takes no further words.
  `ripr check help` says to run `ripr help check` (or `--path help` to scope
  to a path named `help`) instead of failing later with
  `scope_filter_matched_nothing`. `ripr explain ID --json` names
  `ripr context --at ID`, the JSON form of the same finding. `ripr help --json`
  no longer lists `--all` as a `check` flag, since `ripr check --all` is
  refused; `--all` only widens `ripr check --help` (#17342).
