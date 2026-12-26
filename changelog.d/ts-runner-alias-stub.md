<!-- section: Fixed -->
- TypeScript: when a Vitest `alias` or a Jest `moduleNameMapper` entry sends an imported workspace module to a stub file, the tests that config governs no longer credit the real module, so an edit there no longer reads `exposed` from a test that never loads it. The finding names the config line. An alias onto the module's own source or package keeps its credit (#20821).
