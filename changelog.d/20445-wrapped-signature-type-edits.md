<!-- section: Fixed -->
- TypeScript: an edit that only changes types on a line of a wrapped signature
  (`version: 0x30 | 0x50,` to `version: 0x30 | 0x50 | 0x70,`), on a union
  member's own line, or in an `as` / `satisfies` cast is no longer reported as
  changed behavior. It could read `exposed` before, although no test can tell
  the versions apart (#20445).
