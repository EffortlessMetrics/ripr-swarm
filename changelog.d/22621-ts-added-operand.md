<!-- section: Fixed -->
- TypeScript: an exact test of a newly added alternative now earns `exposed`. When `s === "a"` becomes `s === "a" || s === "c"`, `expect(f("c")).toBe(true)` passes on the new version alone; ripr asked for an empty or missing input instead (#22621).
