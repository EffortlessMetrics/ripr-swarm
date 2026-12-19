<!-- section: Internal / CI -->
- The hosted test shards remove the runner image's unused SDKs (.NET,
  Android, GHC, Swift, CodeQL) before building, and log free disk before and
  after. Shard 1 ran the runner's root disk full in several merge groups,
  which stopped every group behind it (#19822).
