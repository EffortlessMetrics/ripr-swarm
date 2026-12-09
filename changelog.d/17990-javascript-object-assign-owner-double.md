<!-- section: Fixed -->
- JavaScript/TypeScript: a test file that writes a substitute over the changed function with `Object.assign(module, { name: fake })`, or that writes the CommonJS module table (`require.cache[...] = ...`) or replaces `Module.prototype.require`, no longer reads `exposed` through that file; a write of another member still does (#17990).
