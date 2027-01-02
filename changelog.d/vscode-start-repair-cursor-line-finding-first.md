<!-- section: Fixed -->
- VS Code `ripr: Start Current Repair` no longer acts on a gap or spot
  diagnostic elsewhere in the file when the finding on the cursor line has
  a start of its own (its TypeScript repair instructions, or its fix-site
  test under the default settings). A gap or spot on the cursor line keeps
  priority (#23060).
