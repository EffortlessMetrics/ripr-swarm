<!-- section: Fixed -->
- TypeScript reads Vitest table registrations through a directly renamed
  `test` or `it` import and discloses active registrations with unreadable
  rows. A single synchronous equality assertion through the row callback's
  named Vitest context can now retain its observed and expected values (#10760).
