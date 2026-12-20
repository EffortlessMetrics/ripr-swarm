<!-- section: Internal / CI -->
- The docs-only gate job of the required run allows 90 minutes (was 45). A
  cold docs-only merge-group entry was cancelled at 45 minutes with
  `precommit` still linting, which removed it from the queue with no source
  failure (#19791).
