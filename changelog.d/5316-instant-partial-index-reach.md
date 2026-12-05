<!-- section: Fixed -->
- Instant and other partial-index diff runs abstain as `static_unknown` instead of reporting a definite `no_static_path` when unchanged test files, or unchanged source files with inline `#[cfg(test)]` modules, were excluded from the index (#5316).
