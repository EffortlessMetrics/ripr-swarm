<!-- section: Fixed -->
- TypeScript: a JavaScript `node:test` suite whose import clause spans several lines now receives its `node --test <file>` verify command under a dispatching `scripts.test`, and a file that also calls an unbound harness-global registration such as `describe.skip` no longer receives that direct command (#19946).
