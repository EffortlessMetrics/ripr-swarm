<!-- section: Changed -->
- `ripr check` on a large Rust workspace reads module declarations and cfg gates for base-owner identity on a worker pool, with one shared token walk per file, instead of serially on one thread (ripr-swarm, 1,842 files: about 11 s to about 3.3 s for this phase), with unchanged findings (#13577).
