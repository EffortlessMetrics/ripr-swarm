<!-- section: Fixed -->
- TypeScript guard-entry analysis recognizes a strict `typeof opts.kind`
  check at function entry when a test passes a single literal property.
  An assertion from a call that skips the changed arm no longer earns
  `exposed` for that arm (#15261).
