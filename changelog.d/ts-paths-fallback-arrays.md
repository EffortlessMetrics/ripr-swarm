<!-- section: Fixed -->
- TypeScript preview: a `compilerOptions.paths` fallback array such as
  `"@/*": ["generated/*", "src/*"]` now resolves the way `tsc` does, to the
  first target that exists, instead of leaving every import through that key
  `no_static_path`. A later target is used only when nothing at all sits at
  the earlier one; a declaration file, a directory, or two candidate files
  there keep the import unresolved and disclosed. A target file or directory
  that exists only in another letter case is treated the same way on every
  host, so a Windows or macOS checkout reads like a Linux one. A target
  written with an extension (`generated/*.mjs`) no longer accepts a same-named
  file of an unrelated type (`owner.ts`), and under `node16`/`nodenext` an
  extensionless first target with a later one stays unresolved because the
  answer depends on the importing file's module format. Cached facts now
  follow the directories a fallback list reads, so a generated file appearing
  at an earlier target is seen on the next run (#16002).
