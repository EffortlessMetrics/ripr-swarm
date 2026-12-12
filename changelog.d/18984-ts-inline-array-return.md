<!-- section: Fixed -->
- TypeScript and JavaScript now recognize a change such as `if (result.length === 0) return [];` to `return [""];` as a return-value change when an exact test checks the previous array. This gives the guarded return the same credit as the braced version (#18984).
