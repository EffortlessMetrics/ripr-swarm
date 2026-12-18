<!-- section: Internal / CI -->
- The manual `Linux Nextest Shards` lane's `partition-check` now names the
  shards whose test list it did not receive and reports that the partition
  was not measured. An interrupted shard used to surface as three
  `No such file or directory` lines with no summary (#17206).
