<!-- section: Fixed -->
- TypeScript: a throw test at the limit of a text or list length (`if (name.length > 50) throw ..`, tested with `expect(() => save("a".repeat(50))).toThrow("too long")`) now closes the finding, also when the limit stands beside other conditions such as `typeof name !== "string" || ..` (#20342).
