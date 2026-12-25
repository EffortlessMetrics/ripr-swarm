<!-- section: Fixed -->
- `ripr check`, `ripr pilot` and `ripr repair` no longer hang forever when a cache entry under `target/ripr/cache` (or `RIPR_CACHE_DIR`) or the report `target/ripr/pr/canonical-delta.json` is a FIFO, device or socket. Such an entry now reads as unusable and is recomputed, and an unreadable report is named in the usual error (#20526).
