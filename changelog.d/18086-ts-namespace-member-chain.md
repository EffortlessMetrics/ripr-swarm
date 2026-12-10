<!-- section: Fixed -->
- TypeScript: a test that calls a function through `export * as ns` links
  (`z.util.fn()`, `z.core.util.fn()`, or `import * as ns; export { ns }`) is now
  related to the function's module instead of reading `no_static_path`. Every
  link must resolve through a namespace re-export to the module that declares
  the called name; a same-named function in another module, a rebound,
  spied, assigned, optional-chained or aliased chain stays unrelated (#18086).
- A class constructed through the same chain (`new z.util.Cart().total()` with
  `export * as util from './core/cart'`) reads `exposed` as a direct owner
  call, while a function called through the chain reads `weakly_exposed` and a
  same-named class in another module stays `no_static_path`. A namespace link
  colliding with an `export *` name stays `weakly_exposed`, and `z.util!.fn()`
  stays unrelated (#18086).
