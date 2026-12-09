<!-- section: Fixed -->
- TypeScript: a test that loads fixture modules by a computed path
  (`await import(resolve(dir, name))`, `require(file)`) no longer lets ripr
  report "no test path" for an owner those modules import. The finding now
  reads `static_unknown` and names the loading test and the importing module.
  On superstruct this turns 290 of 334 false `no_static_path` readings into an
  honest unknown against StrykerJS (#18359).
