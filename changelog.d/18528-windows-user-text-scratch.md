<!-- section: Internal / CI -->
- `cargo xtask check-user-text` now finds a scratch directory outside the
  checkout on Windows: the per-user local application directory and the
  system temporary directory are candidates there, and an automatic candidate
  inside another Git work tree is refused, so the repository's own
  `.cargo/config.toml` no longer leaves the check without a scratch and
  failing with "no scratch directory outside the checkout" on a Windows
  host (#18528).
