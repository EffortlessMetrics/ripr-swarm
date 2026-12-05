<!-- section: Fixed -->
- An audited drop-in crate (verification preludes, pass-through wrappers,
  logging and value macros) is trusted only when its locked release also
  satisfies every manifest requirement for the crate, so a lock not yet
  refreshed after a manifest edit no longer earns credit (#16334).
