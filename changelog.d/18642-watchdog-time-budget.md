<!-- section: Internal / CI -->
- PR Staleness Watchdog stops its sweep inside a time budget, reports heads it
  did not reach, and rotates its starting head per run so a deep queue no
  longer hits the job cap and loses its summary (#18642).
