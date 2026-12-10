<!-- section: Fixed -->
- TypeScript now uses the same import identity for a runner registration as it
  does for other uses of a CommonJS namespace member. An unproven pick from a
  mutable namespace no longer registers a test (#10600).
