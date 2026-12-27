<!-- section: Fixed -->
- TypeScript preview: after an edit such as `value === undefined` to
  `value === null`, the repair packet was complete and asked for one more check
  of an existing call, `expect(ser("a")).toBe(expected)`, which passes on both
  versions. The packet now stays open and names the missing input (#21888).
