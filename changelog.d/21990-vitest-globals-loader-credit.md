<!-- section: Fixed -->
- TypeScript preview: a Vitest globals test file that another workspace
  file loads (including `import.meta.glob`, directory imports, alias-like
  specifiers, and `setupFiles`) no longer loses credit when the Vitest config
  `include` list leaves it out, and the loader scan runs once per workspace
  instead of once per left-out file (#21990).