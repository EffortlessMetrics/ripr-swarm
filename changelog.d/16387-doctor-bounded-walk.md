<!-- section: Fixed -->
- `ripr doctor` no longer walks an oversized directory without limit. Language
  detection skips build, cache and virtual-environment directories and stops
  after 25,000 entries. When a scan stops early, `doctor` says so, and so do
  `ripr config show` and the instructions `ripr init --agents` writes. The
  cache-size and Perl file counts are bounded too; `doctor --json` then marks
  them with `cache.size_partial` or `perl_preview.counts_partial`. `doctor`
  prints progress on stderr, takes `--quiet`, and exits 130 on Ctrl-C
  (#16387).
