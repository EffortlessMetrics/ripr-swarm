<!-- section: Fixed -->
- TypeScript: `ripr check` from the repository root follows a package `tsconfig.json` that inherits `paths` through a relative `extends` chain or a same-directory `references` project. Tests that import through such an alias (the usual Nx layout) read `static_unknown` with no related test there, while the same diff read `exposed` from a subdirectory (#20820).
