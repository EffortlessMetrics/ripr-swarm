<!-- section: Internal / CI -->
- `cargo xtask check-architecture` now refuses any new inline `#[cfg(test)]` module in either published crate, against per-file ceilings in `policy/inline-test-modules.txt` that can only fall, and the source-role scan skips files reachable only as out-of-line `#[cfg(test)]` modules (#15193).
