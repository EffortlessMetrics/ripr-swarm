<!-- section: Internal / CI -->
- Merge-queue runs stop at their next checkpoint when an entry ahead of them
  in the same composition has already failed its required result. Such a run
  cannot land, and it used to keep building and testing for 20 to 40 minutes
  (#17438).
