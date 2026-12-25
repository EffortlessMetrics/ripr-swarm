<!-- section: Changed -->
- The published `ripr.toml` fingerprint no longer moves with line endings
  alone. A Windows `core.autocrlf` checkout and a Linux CI run of one
  committed config now report the same `identity.config_identity`, agent
  receipt `config_fingerprint` and agent brief fingerprint. An LF config keeps
  the value it had (#14230).
