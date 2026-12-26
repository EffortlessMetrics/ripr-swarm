<!-- section: Internal / CI -->
- The hosted Rust test shards compile the memory-heavy library test unit before
  the integration targets instead of beside it. In measured trials the shard test
  build took about 22 minutes instead of about 25, with far less swap (#20418).
