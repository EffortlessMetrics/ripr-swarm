<!-- section: Internal / CI -->
- The main-health sentinel retries transient GitHub API faults, reports a main
  that moved during observation as superseded instead of red, and no longer
  turns a green run red when the tracker search fails (#17171).
