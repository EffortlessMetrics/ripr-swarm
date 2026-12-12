<!-- section: Fixed -->
- TypeScript and JavaScript preview: when `package.json` names no test
  framework, ripr no longer prints `<pm> test -- <file>` for a
  `scripts.test` that chains commands, dispatches to other scripts or runs
  a build tool, since that command cannot run one file. When
  `scripts.test` cannot take a file (or is missing) and the related test
  imports `node:test`, the verify command is `node --test <file>`;
  otherwise no command is invented (#15624).
- The TypeScript added-fallback limitation names the operand, such as
  `i.name` for `items.map((i) => i.name || 'none')`, instead of printing the
  whole arrow function (#17028).
- For a saved diff that only deletes code, the language server's scope
  disclosure, empty-scope diagnostic and hover now say so and no longer
  suggest setting a base, which cannot make deleted code analyzable
  (#16992).
