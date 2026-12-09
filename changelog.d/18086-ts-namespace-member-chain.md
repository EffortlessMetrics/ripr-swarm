<!-- section: Fixed -->
- TypeScript: a test that calls a function through `export * as ns` links
  (`z.util.fn()`, `z.core.util.fn()`, or `import * as ns; export { ns }`) is now
  related to the function's module instead of reading `no_static_path`. Every
  link must resolve through a namespace re-export to the module that declares
  the called name; a same-named function in another module, a rebound,
  spied, assigned, optional-chained or aliased chain stays unrelated (#18086).
