<!-- section: Fixed -->
- TypeScript no longer credits a skipped branch when its first-level guard reads an argument property (`opts.kind === 'a'`, `typeof opts.kind`, `Array.isArray(opts.items)`) or a local derived from one (`const kind = opts.kind;`, `const { kind } = opts;`) after other side-effect-free declarations (#15261).
