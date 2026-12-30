<!-- section: Internal / CI -->
- `cargo xtask precommit` and `ci-policy` now check that `policy/relocation-indirect-owners.txt` lists every published source file loaded through `#[path]` or `include!`, before their slow steps. Until now only a merge-queue test did. The scan lexes files in parallel, and a local run without `python3` says the check was not run (#19956).
