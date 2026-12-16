<!-- section: Internal / CI -->
- The merge-queue check that stops a run behind a failed entry now looks at
  every group between the run and `main`. It used to start from the group
  directly ahead, found nothing to read, and never stopped a run (#17438).
