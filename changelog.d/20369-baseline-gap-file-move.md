<!-- section: Fixed -->
- `ripr gate --mode baseline-check` joins a baselined Rust gap across a file
  move when the reviewed owner no longer appears on the recorded path, without
  re-hashing `canonical_gap_id` or forgiving a genuinely new gap in another file
  (#20369).