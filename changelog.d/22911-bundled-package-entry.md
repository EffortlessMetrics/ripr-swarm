<!-- section: Fixed -->
- TypeScript monorepos: tests that import a workspace package by name are related to its source when the package is built into one bundle named after it (`dist/xstate-react.cjs.js`, or `dist/floating-ui.react.utils.mjs` for its `./utils`), or into `dist/src/`. (#22911)
