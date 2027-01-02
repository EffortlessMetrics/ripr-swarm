<!-- section: Fixed -->
- TypeScript: a test that loads compiled files (`../build/lib/index.js`) is tied to the source also when two `tsc` project files write them, as `tsconfig.json` and a `tsconfig.test.json` that extends it, if both state the same `rootDir` and `outDir`. Every change in such a project read "no test path". (#23585)
