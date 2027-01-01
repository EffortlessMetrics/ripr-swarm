<!-- section: Fixed -->
- `ripr --version` and `ripr doctor` no longer keep a stale `-dirty` stamp
  after you stage a source edit, restore the file on disk to the build
  commit and then unstage the edit (#19433).
