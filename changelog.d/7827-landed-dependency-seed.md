<!-- section: Internal / CI -->
- Hosted Rust shards can reuse an immutable dependency-only seed from a successful
  landed native merge group after exact compatibility, provenance and payload
  checks, while retaining cold fallback and all required Cargo and test work;
  only an already required merge-group shard may produce the bounded seed (#7827).
