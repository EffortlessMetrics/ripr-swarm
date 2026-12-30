<!-- section: Fixed -->
- TypeScript: `await expect(load()).rejects.toMatchObject({ code: "E_BAD" })` no longer earns `exposed` for an edit of the thrown error's message or of another argument that cannot change a listed field. An object that lists the changed field keeps its credit (#20319).
