<!-- section: Fixed -->
- TypeScript and JavaScript: a test file that writes to its required module as
  `m[key] = fake`, through `const o = m`, or through a helper of that file no
  longer reads `exposed` for the replaced function. When ripr cannot read which
  object or member a test file writes, the finding now says it cannot rule out a
  replacement, and a write to a fresh `({})` counts as none. Advice for a tape,
  tap or AVA test file no longer names Jest or Vitest (#21857).
