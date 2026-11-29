<!-- section: Changed -->
- A `ripr.toml` inherited from an ancestor directory that enables TypeScript or
  Python no longer stops a ripr binary built without that language's Cargo
  feature. That build analyzes Rust, names the changed TypeScript or Python
  files in a `language_adapter_unavailable` limitation with the missing
  feature, and marks the run incomplete. A `ripr.toml` in the analysis root
  itself is still refused with the missing feature named (#16130).
