# RIPR-SPEC-0258: TypeScript committed snapshot entry

Status: proposed

Owner: product / analysis

Created: 2026-10-13

Linked proposal:

- None yet

Linked ADRs:

- None yet

Linked plan:

- None yet

Linked issues:

- #6654 (TypeScript corpus cases scored false after RIPR-SPEC-0243)
- #12465 (snapshot subject binding on effect seams)

Linked PRs:

- #6686 (TypeScript verdict corpus)

Support-tier impact:

- No tier change. TypeScript stays Preview.
- Claim boundaries remain governed by
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- Register this spec in `policy/doc-artifacts.toml` and
  `.ripr/traceability.toml`.
- No schema version bump. No new oracle kind, strength, class, relation
  reason or limitation name.
- Rust is not changed.

## Problem

The TypeScript verdict corpus reads `jest-spec0234-ex03` as a false gap:

```ts
// src/priceEx03.ts
export function priceEx03(amount: number): number {
  if (amount > 100) {
    return amount - 10;   // before
    return amount - 20;   // after
  }
  return amount;
}

// test/priceEx03.test.ts
test("priceEx03", () => {
  expect(priceEx03(150)).toMatchSnapshot();
});

// test/__snapshots__/priceEx03.test.ts.snap
exports[`priceEx03 1`] = `140`;
```

RIPR-SPEC-0243 reads every `toMatchSnapshot()` as `snapshot` / medium with
`typescript_snapshot_discriminator_unresolved`, and RIPR-SPEC-0247 rule 3
promotes only a literal inline snapshot. The finding stays
`weakly_exposed`, although Jest compares `130` with the committed `140` and
fails.

## Behavior

**Rule 1. A committed entry the assertion compares with pins the value.**
`expect(...).toMatchSnapshot()` with no argument, or under Jest with one
hint argument (rule 2), reads `snapshot` /
strong, without `typescript_snapshot_discriminator_unresolved`, when the
runner's entry for it can be named and is committed:

- the snapshot file is `__snapshots__/<test file name>.snap` beside the
  test file, read under the per-file read cap, and its first line starts
  with `// Jest Snapshot v1` or `// Vitest Snapshot v1`. When the repository
  can list its tracked `*.snap` files (one `ls-files` call per run), the file
  must be one of them: an untracked or ignored snapshot file is a local file
  CI never sees, so a `--worktree` run no longer credits it. When the
  repository cannot answer (an export, no repository, the tool unavailable)
  the file is read as before. The same holds when the repository tracks
  nothing under the analysis root (a scratch copy, nothing staged yet), or
  when the nearest `.git` entry is not the work tree git itself discovered
  (a stub), or an inherited `GIT_DIR` / `GIT_WORK_TREE` selects another
  repository;
- no `package.json`, `jest.config.*`, `vitest.config.*`, `vite.config.*`
  or `vitest.workspace.*` in the test file's directory or any ancestor up
  to the root mentions `snapshotResolver`, `resolveSnapshotPath`,
  `snapshotEnvironment`, `updateSnapshot`, `snapshotFormat`, `--update`, `-u`
  after whitespace, a shell quote or a JSON escape of either (`\t`, `\n`,
  `\r`, `\f`, `\v`, `\u0020`, `\"`), alone or bundled in a short-flag
  cluster (`-iu`), or `"-u"`, no runner config holds an
  `update` key (`update:`, `update :`, `"update":`, a computed `["update"]:`,
  a member assignment `config.update = ...` or compound `||=` / `??=` /
  `+=`, with comments allowed between the key and the `:` or `=`), no runner config other than
  `package.json` names `projects`, `workspace` or `root` as a key (plain,
  quoted, computed `["projects"]:`, JS shorthand, or a member assignment
  `config.projects = ...`), since those keys delegate to config files this
  walk does not read (a Jest `projects: [...]` whose elements are all inline
  object literals with no `rootDir`, `roots`, `root`, `workspace` or
  `projects` key and no `preset` other than a `ts-jest` preset delegates to
  nothing and is read, whether the key is bare or quoted and wherever a
  comment mentions the word, and a regex literal such as `globals: { tag: /a(b)/ }` is a value, not a call, #10139), and a quoted property value (`displayName: "projects"`) is a value, not a key, while a string passed to a call or bound by `=` (`Object.defineProperty(c, 'root', ..)`) keeps the refusal, while a config holding a template literal, a `/` (regex or division) or an unterminated string keeps the refusal (#10295), no `package.json` passes a config, project list or root
  by path (a script flag `--config`, `--config=`, `-c`, `-cx`, `--projects`,
  `--rootDir`, `--root`, `-r`, `--dir` or `--workspace`, or a `"projects"` or
  `"rootDir"` key), and each such file reads; a `<stem>.config.<ext>` whose
  stem has a `.`, `-` or `_` separated part `jest`, `vitest` or `vite`
  (`jest.unit.config.js`) is read the same way; a moved file or a run that
  rewrites snapshots no longer fails on a changed value. The walk continues
  above the analysis root, starting from the canonicalized root so a
  symlinked root climbs its real parents, up to the first directory holding
  a repository marker (at most 16 levels; a submodule's `.git` file, whose
  pointer identifies the superproject's module directory, does not end the
  walk, so the reader continues to the superproject's marker), or to the
  filesystem root when that is within 16 levels and no marker is found (nothing above is a
  repository, and any config there is still read). When 16 levels pass with
  neither a marker nor the filesystem root, the repository boundary is
  unknown (an export without `.git` inside a larger tree, or a deep nest) and
  the reader refuses. A symlinked directory inside the root, and a symlinked
  `__snapshots__` directory, are refused;
- the header agrees with the runner those files name: a Vitest header
  needs a `vite*` config or a mention of `vitest`, and a Jest header needs
  neither. The header names the runner that wrote the file, and the other
  runner keys titles with its own separator;
- the file holds no `.concurrent` test, which may record a snapshot under
  another test's title;
- in a committed-history run (the default diff), neither the snapshot
  file nor any `package.json` or runner config in those directories differs
  from `HEAD` (edited, deleted, untracked or ignored): the test file is read
  at `HEAD`, so its entry must be the one `HEAD` holds;
- every snapshot matcher call in the test file sits in a test body (text
  `Snapshot`, then after optional whitespace, block comments and `//` line
  comments (ending at LF, CR, U+2028 or U+2029) `(`, `<`, `!`, `?.`,
  `.call`, `.apply`, or a quoted bracket access closed by `]`, counts one;
  counting inline snapshots, which advance the same counter; comments and
  strings only over-count, which refuses). A matcher-shaped name (a word
  starting `toMatch` or `toThrowErrorMatching` and ending `Snapshot`) used any
  other way is a value reference that may be called any number of times
  later, and counts as two so it is never credited as the one call: the
  parenthesised `(a.toMatchSnapshot)()`, a cast `a.toMatchSnapshot as any`,
  `satisfies`, an alias `const f = a.toMatchSnapshot; f()`, an argument or a
  destructuring (#8895). So does `.bind`, which stores the callable (`const f
  = a.toMatchSnapshot.bind(null); f(); f()`). This is refuse-on-presence
  rather than call tracking: the lexical counter does not follow `f()`, so the
  reference itself refuses, and so do an `import { toMatchSnapshot }` and a
  comment or string naming the matcher (a lexical counter cannot tell them
  from a use). A word that only begins with `Snapshot`, a standalone
  `Snapshot` and other `...Snapshot` names (`getSnapshot`, `type
  FooSnapshot`) count zero unless called; a matcher name followed by a
  non-ASCII identifier part such as U+0301 or U+200C is read as a value
  reference and refuses,
  so no hook or helper advances the counter;
- the test body holds exactly one such call, and this assertion is its
  only `toMatchSnapshot`, with no argument or with the rule 2 hint;
- no other test's describe titles and title join to the same key, or to a
  `<titles>` that the key extends with `: ` under Jest or ` > ` under
  Vitest, since that test's call may carry a hint that makes the same key
  and would share the counter;
- no title holds `` ` ``, `\`, `$`, a line break or nothing, which the file
  escapes or the runner formats;
- the file holds the entry `<titles> 1` exactly once, at the start of a
  line as the runner writes it, as a parsed top-level assignment, and no
  `<titles> 2`, where `<titles>` joins the describe titles and the test title with a
  space for Jest and with ` > ` for Vitest, followed under rule 2 by
  `: <hint>`. A second entry means the assertion ran more than once when
  the file was written. A matching assignment nested in another construct
  also refuses credit because it can overwrite the entry or add a counter.
  A parse error or refused parser worker keeps medium; text inside comments
  or other values is not an entry.

**Rule 2. A Jest hint names its entry.** Jest's
`toMatchSnapshot(hint)` records its entry under `<titles>: <hint>
<counter>`, with the counter kept per hinted name (jest-snapshot 30.2.0
builds the name as `` `${currentTestName}: ${hint}` `` when the hint is
non-empty and counts per that name in `SnapshotState.match`). A call reads under rule
1 with that key when the file's header is `// Jest Snapshot v1` and its
one argument is a single- or double-quoted string literal, followed by
`)` after optional whitespace, that is not empty (Jest drops an empty
hint) and holds no `` ` ``, `$`, `\` or line break, so its source text is
its value and the file writes it unescaped. The body must name
`toMatchSnapshot` once, so the hint read is the credited call's even when a
string or comment also names the matcher. A template, an identifier, a
concatenation, a comment before the literal, a second argument, and every
Vitest hint keep the RIPR-SPEC-0243 reading.

A matcher with a property-matcher argument, any other hint, `.not`, an inline
snapshot without a literal and every refused shape keep their
RIPR-SPEC-0243 / RIPR-SPEC-0247 reading. The class still follows the
RIPR-SPEC-0243 ladder, including the observation guard.

**Rule 3. On an effect seam a snapshot must name the owner result (#12465).**
A snapshot serializes only the value it names, whether its expected text is
inline (RIPR-SPEC-0247 rule 3) or a committed entry (rule 1). For a
`SideEffect` or `CallDeletion` seam the observation guard therefore confirms
a `snapshot` assertion only when its asserted subject is on an allowlist:

- the whole result of one owner call: `expect(owner(x))` or
  `expect(await owner(x))`, also through an owner-module namespace receiver or
  a rename local, where the owner's bare name counts only when no import
  binds it to another module (`import { enqueue as real } from owner` beside
  `import { enqueue } from other` leaves `enqueue(..)` unrelated) and the
  test does not redeclare it; for a method owner, `expect(receiver.m(x))` where the
  receiver is a local the test constructs from the owner's class
  (`const receiver = new Owner()`, the whole initializer, not a conditional,
  logical or call-chain expression that merely contains `new Owner()`),
  declares exactly once in the test body
  (an inner block, function, parameter, `catch` or loop binding of the same
  name refuses) and reads only as `receiver.<member>(..)` (a rebinding of the
  receiver, or `receiver.m = ...`, refuses). The test must also only
  construct the class (`new Owner(..)`) and never mention `prototype`, so
  `Owner.prototype.m = ...` and `jest.spyOn(Owner.prototype, 'm')` refuse;
- a local bound once to such a call (`const r = owner(x)`), declared exactly
  once and read only by its declaration and by `expect(r)`. Any other read of
  the name in the test's code refuses: a reassignment, a destructuring target
  (`({ r } = ..)`, `[r] = ..`, `({ ...r } = ..)`), a loop binding
  (`for (const r of ..)`), a nested parameter or an escape to another call.

Any other subject, including an unrelated local, a literal, a member or call
on the result and a spy's recorded calls (`spy.mock.calls`), earns no snapshot
credit and is not read as a side-channel observation either, so the finding
keeps the weak reading. Deliberately uncredited, and pinned by a test: a
typed local (`const r: string[] = owner(x)`) and a cast, parenthesized or
non-null subject (`owner(x)!`, `(owner(x) as T)`, `((owner(x)))`), since the
allowlist reads only the plain forms above. A spy snapshot that does pin the
change is likewise weak by design: resolving a spy to the owner's effect is not
attempted, and the allowlist never turns it into credit
(`typescript_snapshot_effect_spy_calls_weak`). The guarantee is limited to the
shapes the allowlist reads: runtime patching of the owner that the test source
does not show (a setup file, a module mock) is not modeled. This mirrors the Rust subject
binding (#8120/#8121). Value seams already require the observed expression to
reference the owner and are unchanged. The oracle grade (`snapshot` /
strong) is unchanged; only its confirmation of the effect seam is bound to the
subject.

### Decisions

1. **Read the committed file.** The runner compares the serialized value
   with the committed entry and fails on any difference (`--ci` also fails
   on a missing entry), so the entry is as much a discriminator as a
   literal inline snapshot. This reverses the RIPR-SPEC-0247 rule 3 choice
   to keep a committed file medium because its content is not in the test
   diff: whether a reviewer reads the expected text does not change
   whether the test fails. Rejected: keep medium, which leaves a
   discriminated case false actionable and asks for a test the user
   already wrote.
2. **Name the entry, or refuse.** Only an entry the reader can name from
   the test file reads strong. Rejected: credit any entry under the test's
   title, which credits an assertion a hook's or another call's entry
   satisfies.

### JSON command escapes

Before checking package-script command flags, decode JSON escapes once.
`\uXXXX` accepts either case of hexadecimal digit, including a UTF-16
surrogate pair. Encoded whitespace, dash, flag letters and shell quotes have
exactly their decoded command-text meaning: `jest\u000A-u`,
`jest \u002d\u0075`, `jest\u0022-u\u0022` and
`jest\u000D--config cfg/jest.js` refuse snapshot credit. The same decoding
applies to long update flags and config-path flag separators.

An escaped literal backslash stays literal: JSON script text
`jest\\u000A-u`, `jest\\n-u` and `jest\u005cu000A-u` do not manufacture
whitespace or an update flag by decoding again. Flag-free commands and
`--ci` retain their earlier reading. This is lexical command normalization;
config inheritance, project delegation and shell evaluation retain their
existing rules and limits.

### Known limits

- The snapshot file and configs are read from the working tree. A
  committed-history run refuses when one differs from `HEAD`; a
  `--worktree` run reads the working tree throughout, except that the
  snapshot file must be tracked when the repository can say. A tracked file
  whose staged or working-tree bytes differ from `HEAD` is read as it is in
  a `--worktree` run; the tracked check does not compare content.
- The config walk is memoized per analysis run, so a config edited while
  the run is in flight (an LSP session between two files of one run) is
  seen by the next run, not the current one.
- A test registered from a template title (`%s`, `%#`, a non-literal
  describe title) has no matching entry and stays medium. A `test.each`
  with one row and a literal title runs once and can read strong.
- A runner config passed by path is not read; a `package.json` script that
  passes one refuses instead. A config that names `projects`, `workspace` or
  `root` is not followed into the files it names; it refuses instead, except
  a plain inline `projects` array (#10139). A
  computed root key built at run time (`["pro" + "jects"]`) refuses: its
  final key cannot be established without evaluating the expression. A config above the
  repository boundary is not read.
- An unread `preset` in the exported Jest config or the `jest` object in
  `package.json` withholds strong snapshot credit. The known `ts-jest`
  presets retain credit. Unrelated objects and transform options do not
  choose the Jest preset (#9940, #10139). A binding destructured from
  `module` (`const { exports: cfg } = module`) is the exported config; any
  other use of `module` that could carry the export elsewhere (a rest copy,
  an alias of `module`, a call argument) withholds credit too.
  CommonJS top-level `this` also names the initial exports object. An
  arrow inherits that receiver. Ordinary functions, class methods and
  initializers bind their own `this`. Computed class keys use the enclosing
  receiver. A preset write or a call receiving the CommonJS receiver
  follows the same rule as `exports` (#19018).
  A direct `eval(...)` call in a Jest config withholds credit too: its
  string runs with the config's receiver and bindings and is not read.
  The preset scan names a receiver only through `exports`, `module.exports`,
  the wrapper `this` and their aliases. One of those names in a position the
  reader does not follow (a returned value, an array element, a property
  value, a conditional operand, a constructor argument) can reach a receiver
  it cannot name, so it withholds credit, whatever is written afterwards.
  Followed positions are a member receiver, an alias initializer or
  assignment (including a destructuring default onto a plain name, which
  aliases it), a write destination, an export (including the interop
  spelling `module.exports.default = config`), a known wrapper argument, a
  `typeof` operand, a loop subject and a spread copy. An unknown preset
  written on a call result (`cfg.valueOf().preset = 'custom-project'`)
  withholds credit too
  (#19468).
  A spread on the root config object
  (`...require("./jest.base")`, `...baseConfig`) and a root key built from a
  variable (`[name]: ...`) refuse too, since the unread base may carry a
  snapshot override (#9940). Spreads in arrays
  (`[...defaults.moduleFileExtensions]`) and in nested objects
  (`transform: { ...preset }`) are not root keys and keep the credit. A
  regex literal, a `function` keyword, a block arrow body, or a string or
  comment the scan cannot close refuses, since the root could hide behind it.
  A CommonJS Jest config containing only function declarations and empty
  statements leaves the initial export untouched. After export checks it
  needs no root scan. Any call, assignment or export at the top level keeps
  the root scan, including a function exported as a config factory.
- Export admission (#9940) reads default exports, local default re-exports,
  TypeScript `export =`, and CommonJS `module.exports` / `exports.default`
  assignments (including literal bracket keys). It accepts a plain
  object, a chain of at most 32 local initialized bindings, and a one-argument
  `defineConfig` imported from `vite` or `vitest/config` (including an import
  alias). An unread exported call result such as `mergeConfig(base, {...})`
  or `Object.assign({}, base)` refuses; arbitrary wrappers are not evaluated.
  The `test` subsection is runner configuration too: unread values, spreads,
  and variable-computed keys there refuse. Other nested data, such as
  `transform: {...data}`, and array spreads stay supported.
- Variable-computed member assignments on the admitted config or its `test`
  subsection refuse, as do reassignment of a resolved config binding,
  writes to relevant destinations nested in array/object assignment patterns
  (including defaults, rest and TypeScript target wrappers), loop assignment
  destinations, and passing that config to an unread call
  (for example `Object.assign(config, base)`). Literal member keys are decoded before checking for snapshot or
  delegating overrides. A computed read/comparison is not a write. The reader
  does not perform general JavaScript dataflow: aliases created after the
  admitted binding, method side effects, prototype changes, and arbitrary
  external mutation are not established by this bounded admission check.
- Comments between a member dot and its key, including a line comment on an
  earlier line (`config. // c` then `projects = ...`), do not hide the
  member write. The AST check also covers this spelling when an earlier
  division expression makes the legacy text scan retain unnormalized text.
- A `.git` directory nested in a larger repository (a vendored clone) cannot
  be told from the repository top, so it ends the walk and a config above it
  is not read. A worktree `gitdir:` pointer and a `.git` file with no
  readable pointer end the walk the same way; only a submodule pointer (a
  `gitdir:` target with a `modules` path component) is skipped. A submodule
  may itself be named `worktrees`, and a worktree of a submodule cannot be told
  from a nested submodule path, so an ambiguous `modules` target reads as
  a submodule. A target ending in `.git/worktrees/<id>` identifies a linked
  checkout even if a directory above the repository or the ID itself is named
  `modules`. For a separately stored Git directory, a matching worktree
  backlink and `commondir` record can also identify a linked checkout. A
  linked checkout can itself occupy a submodule path. When an enclosing
  repository may track it, Git checks the checkout’s literal name in the
  enclosing index. The walk continues for a direct gitlink or an unreadable
  index. A gitlink beneath the checkout does not establish ownership.
- The analysis root itself may be a symlink (it is the user's own checkout
  path and is canonicalized), but every directory below it, and the
  `__snapshots__` directory, must not be; the asymmetry is deliberate.
- Only a `.git` entry is a recognized repository boundary. A Mercurial,
  Subversion, Jujutsu or pnpm-workspace root without `.git` is not one: the
  walk continues past it and reads ancestor configs, and refuses (medium) if
  16 levels pass without a `.git` or the filesystem root.
- The 16-level reach is a bound on the filesystem reads per file, chosen to
  exceed the depth of ordinary monorepo package nesting (`packages/x/y/src`)
  while keeping the walk cheap; deeper nests refuse rather than read on.
- `passes_config_by_path` over-matches (`--configdir`, a `node -r` preload);
  over-matching only refuses, so it costs credit, never adds it.
- Windows junctions and `\\?\` extended paths are untested; the symlink
  checks are `lstat`-based and a junction may not read as a symlink there.
- Configs reached through environment variables or `.yarnrc` indirection are
  not seen.
- Configs above the analysis root are looked for in the working tree, but
  the reader opens files only under the root, so a runner config or
  `package.json` present above it currently refuses whatever it says
  (#20847). So a verified superproject can read strong only when no such
  file exists above the root.
- Within the same Git worktree, a committed-history run also withholds credit
  when `git status` reports such a config as differing from `HEAD`, including
  a deleted config. It does not see a config that the analysed repository's
  own index marks skip-worktree or assume-unchanged: removing or editing one
  behind either bit can still read strong (#20846).
- Scripts that call a shell script or Makefile, and configs reached
  through them, are not seen.
- When the walk crosses a submodule pointer, a committed-history run
  checks the superproject’s `HEAD` for a gitlink to the exact child commit
  and checks the ancestor runner configs against that superproject revision.
  A missing or mismatched gitlink, a changed config, a config the parent
  index marks skip-worktree or assume-unchanged (`git status` cannot see
  it change), or an unresolved superproject keeps the snapshot medium. The
  same 16-level bound covers the entire walk across nested submodules.
- Ordinary submodule development, where the child's `HEAD` is ahead of the
  superproject's gitlink, therefore keeps snapshots medium until the
  superproject commits the new revision.
- A `git worktree add` checkout of a submodule always stays medium: Git
  reports no superproject for it. A submodule analysed with `GIT_DIR`,
  `GIT_WORK_TREE`, `GIT_INDEX_FILE` or `GIT_COMMON_DIR` set (for example from
  a Git hook) also stays medium.
- The superproject check goes upward only. A submodule below the analysis
  root is not checked against its own `HEAD`. Its `.snap`
  files are absent from the root repository's tracked list, so they stay
  medium; when that list is unavailable (for example with `GIT_INDEX_FILE`
  set), a runner config removed there without a commit can read strong.
- An untracked or ignored `.snap` file is refused only in a
  committed-history run; a `--worktree` run still reads the working tree
  (#7708 item 3).
- A stale entry (one that no longer matches the base behavior) already
  fails the test; the reader does not compare entry and behavior.

## Required Evidence

- On the TypeScript verdict corpus, `jest-spec0234-ex03` moves from `gap`
  to `credited` and no other row moves.
- `cargo xtask goldens check` reports no drift.
- Rule 3: no existing fixture or corpus verdict moves, the owner-result
  controls (`typescript_snapshot_effect_owner_result_control`,
  `typescript_snapshot_effect_method_owner_result_control`) read `exposed`,
  and an unrelated, committed-unrelated, rebound-local or spy-calls subject
  reads `weakly_exposed`.

## Non-Goals

- No reading of the entry's value.
- Rules 1 and 2 do not change inline snapshots,
  `toThrowErrorMatchingSnapshot` or `toMatchFileSnapshot`; rule 3 binds the
  `snapshot` credit of both an inline and a committed snapshot to the owner
  result on an effect seam.
- No change to Rust, Python or other languages.

## Acceptance Examples

1. The corpus case: `snapshot` / strong, `exposed`.
2. The same test under `describe("price")` with entry `price priceEx03 1`
   (Jest) or `price > priceEx03 1` (Vitest): strong. A Vitest file keyed
   with a space: medium.
3. No snapshot file, an entry for another test, an unknown header, a
   second entry `priceEx03 2`, or the entry only inside a comment:
   medium.
4. A second snapshot call in the body (inline included), a snapshot call
   in an `afterEach` hook, two tests titled `priceEx03`, tests
   `a b` / `c` and `a` / `b c` (both keyed `a b c`), a `test.concurrent`,
   or an empty title or one holding `` ` ``, `$` or `\`: medium. A Jest
   hint `toMatchSnapshot("cap")` (or `'cap'`) in test `priceSnapHint`
   with the entry `priceSnapHint: cap 1`: strong. The same call against
   only `priceSnapHint 1`, `priceSnapHint: cape 1` or
   `priceSnapHint cap 1`, or with a second entry `priceSnapHint: cap 2`;
   a template, identifier, concatenated, empty or `$`- or `\`-holding
   hint; a second test titled `priceSnapHint` or `priceSnapHint: cap`;
   a string naming `toMatchSnapshot` beside the call; or a Vitest file:
   medium. Under Vitest, `describe("price")` / `test("cap")` beside a
   top-level `test("price")` reads medium, as both may key `price > cap`.
5. A `snapshotResolver` or `updateSnapshot` in `jest.config.js`, a
   `resolveSnapshotPath`, `update: true` or `update : true` in
   `vitest.config.ts`, a `snapshotEnvironment` or `"update": true` there,
   the same in `vite.config.ts` or `vitest.workspace.ts`, `jest -u`,
   `jest --updateSnapshot`, `vitest --update`, `"jest\t-u"` or `["-u"]` in a
   `package.json` at the root or in the test directory, a
   `vitest.config.ts` beside a Jest-headered file, or a Vitest-headered
   file with only a Jest `package.json`: medium. A `jest --ci` script, a
   `package.json` script named `update`, or a plain `vitest.config.ts`
   beside a Vitest-headered file: strong.
6. In a committed-history run, an edited or untracked snapshot file, or an
   edited `package.json` or runner config in the test's directory or an
   ancestor: medium. A `toMatchSnapshot ()` call with a space before `(`
   counts as a snapshot call.
7. A `package.json` script `jest --config config/jest.js` (or `-c`,
   `--config=`), or a `jest.unit.config.js` with a `snapshotResolver`: medium.
   A `jest.unit.config.js` that overrides nothing, or a `jest --ci
   --coverage` script: strong. A `jest.config.js` with a `snapshotResolver`
   above the analysis root, inside the repository: medium; the same file
   when no repository marker and no filesystem root is within 16 levels
   above the root: medium (boundary unknown); a Vitest `vitest.unit.config.ts`
   that overrides nothing: strong; a symlinked test directory or symlinked
   `__snapshots__` directory: medium.
8. A `jest.config.js` with `projects: [...]` or `["projects"]: [...]`, a
   `vitest.config.ts` with `workspace`, `root` or `config.test.root = ...`:
   medium. A `jest.config.js` whose `projects` holds only inline objects
   (`projects: [{ displayName: "unit", preset: "ts-jest" }]`): strong; the
   same array with a path, glob, identifier or spread element, a project
   setting `rootDir` or `roots`, or a package preset
   (`preset: "review-snapshot-preset"`, which Jest merges from a file this
   walk never reads): medium. A `const root = process.cwd()` declaration, a Jest `roots` or
   `rootDir` option: strong. A package whose `.git` file is a submodule
   pointer (`gitdir: ../../.git/modules/app`) under a superproject whose
   `jest.config.js` sets a `snapshotResolver`: medium; the same package with a
   worktree pointer (`gitdir: ../.git/worktrees/app`): strong. In a
   committed-history run, removing a superproject resolver locally keeps
   the child’s snapshot medium, as does removing it behind skip-worktree or
   assume-unchanged. Committing its removal with the correct child revision,
   leaving no runner config or `package.json` above the analysis root, reads
   strong.
9. Rule 3, effect seam (`queue.push("shipped " + id)` in `enqueue`, or in
   `Outbox.send`): `expect(enqueue([], 7))`, `const r = enqueue([], 7);
   expect(r)` and `const box = new Outbox(); expect(box.send(7))` with a
   snapshot of the pushed text: `exposed`. Snapshotting an unrelated local or
   literal, `expect(enqueue([], 7).length)`, a rebound receiver, a receiver
   name redeclared in an inner block or function, a receiver initialized by
   `true ? fake : new Outbox()`, an owner name bound to another module by an
   import, a replaced `box.send`,
   `Outbox.prototype.send = ..` or `jest.spyOn(Outbox.prototype, 'send')`, a
   typed local `const r: string[] = ..`, a cast, parenthesized or non-null
   subject, a spy's `mock.calls`, a local rewritten by `r = ..`,
   `({ r } = ..)`, `[r] = ..`, `({ ...r } = ..)` or shadowed by a
   `for (const r of ..)` loop, with an inline snapshot or a committed `.snap`
   entry: `weakly_exposed`.

## Test Mapping

- `crates/ripr/src/analysis/language/typescript/tests/committed_snapshot_tests.rs`:
  `committed_jest_snapshot_entry_reads_strong` pins example 1;
  `exported_config_mutations_and_unread_merges_refuse` and
  `vitest_config_wrapper_alias_keeps_credit_but_dynamic_test_member_refuses`
  pin #9940 export admission, member writes, unread merges, and plain/nested
  controls;
  `destructured_config_writes_refuse_but_unrelated_patterns_keep_credit` and
  `wrapped_commonjs_exports_track_destructured_config_writes` pin nested
  rebinding/member writes and unrelated destructuring controls;
  `fixtures/typescript_snapshot_destructured_config_write` and its honesty
  corpus case pin the medium public result independently of golden updates;
  `committed_snapshot_keys_join_describe_titles_per_runner` pins example 2;
  `snapshot_without_its_committed_entry_stays_medium` pins example 3;
  `snapshot_whose_counter_cannot_be_named_stays_medium`,
  `committed_jest_hint_entry_reads_strong`,
  `hinted_snapshot_without_its_exact_entry_stays_medium` and
  `hinted_snapshot_sharing_its_counter_stays_medium` pin example 4;
  `snapshot_location_or_update_override_stays_medium` pins example 5;
  `snapshot_input_differing_from_head_stays_medium` pins example 6;
  `generic_or_bracket_snapshot_calls_are_counted_and_refuse` pins the
  counted spellings of rule 1; `line_comment_value_reference_and_alias_snapshot_spellings_refuse`
  and `snapshot_calls_counts_each_spelling`,
  `non_matcher_snapshot_names_do_not_refuse_an_honest_call` and
  `line_comment_ending_in_any_line_terminator_keeps_honest_call_strong` pin the
  #8895 spellings;
  `config_passed_by_path_or_custom_named_stays_medium`,
  `config_above_the_analysis_root_is_read_up_to_the_repository`,
  `config_above_the_root_is_read_only_within_reach_of_the_marker`,
  `symlinked_analysis_root_reads_the_real_parents`,
  `flags_and_keys_that_move_the_runner_config_stay_medium` and
  `walk_without_a_marker_ends_at_the_filesystem_root_or_is_unknown`,
  `config_above_the_root_without_a_repository_boundary_is_not_read`,
  `directories_above_the_root_stop_at_the_repository_boundary`,
  `symlinked_snapshots_directory_stays_medium` and
  `symlinked_test_directory_stays_medium` pin example 7;
  `computed_and_member_spellings_of_delegating_keys_stay_medium`,
  `json_escaped_whitespace_before_the_update_flag_stays_medium`,
  `plain_inline_projects_keep_the_credit_and_every_other_spelling_refuses`,
  `vitest_string_values_are_not_keys_but_real_keys_still_refuse`,
  `submodule_git_file_does_not_end_the_walk` and
  `only_a_submodule_pointer_is_not_a_boundary` pin example 8 and the
  #8768 spellings;
  `untracked_or_ignored_snapshot_file_stays_medium` and
  `snapshot_file_outside_a_repository_is_read_as_before` pin the tracked-file
  check, and `config_walk_and_tracked_list_are_memoized_per_run_only` and
  `memoized_config_verdict_is_per_directory` pin the per-run memo (#7708).
- `crates/ripr/src/analysis/committed_source/tests.rs`:
  `porcelain_parser_records_unrouted_snapshot_inputs` and
  `snapshot_inputs_differ_only_in_their_own_directory` pin the
  committed-history record example 6 reads;
  `committed_parent_runner_config_is_checked_for_a_nested_analysis_root`
  pins the same-worktree parent check;
  `submodule_snapshot_requires_clean_ancestor_configs_and_a_matching_gitlink`
  and `submodule_snapshot_credit_requires_a_verified_superproject` pin the
  superproject check of example 8,
  `nested_submodule_snapshot_is_checked_up_to_the_outermost_superproject`
  pins it across two submodule levels, and
  `linked_worktree_snapshot_is_verified_however_the_root_is_spelled` pins its
  plain linked worktree control.
- `fixtures/typescript-verdict-corpus` labels each example with runtime
  truth: `jest-spec0234-ex03` (example 1) and
  `jest-spec0258-ex02-describe-title` (example 2) read `credited`;
  `jest-spec0258-ex03-no-snapshot-file` (example 3) and
  `jest-spec0258-ex05-update-script` (example 5) read `gap`, as their
  runs let the edit pass; `jest-spec0258-ex04-hint` (example 4) reads
  `credited`; and
  `jest-spec0258-ex06-spaced-call` (example 6's spaced call) reads
  `credited`.

- `crates/ripr/src/analysis/language/typescript/tests/snapshot_subject_binding_tests.rs`:
  `snapshot_of_the_function_owner_result_confirms_the_effect_seam`,
  `snapshot_of_the_method_owner_result_confirms_the_effect_seam`,
  `snapshot_of_an_unrelated_function_subject_reads_weak`,
  `a_bound_local_that_is_rewritten_or_shadowed_reads_weak`,
  `snapshot_of_an_unrelated_method_subject_reads_weak` and
  `typed_locals_and_wrapped_subjects_are_deliberately_uncredited` and
  `an_unrelated_import_of_the_owner_name_does_not_inherit_the_owner_credit`
  pin example 9.
- Fixtures `typescript_snapshot_effect_owner_result_control`,
  `typescript_snapshot_effect_method_owner_result_control`,
  `typescript_snapshot_effect_unrelated_subject`,
  `typescript_snapshot_effect_unrelated_committed`,
  `typescript_snapshot_effect_rebound_local`,
  `typescript_snapshot_effect_receiver_redeclared`,
  `typescript_snapshot_effect_unrelated_import_binding`,
  `typescript_snapshot_effect_conditional_receiver` and
  `typescript_snapshot_effect_spy_calls_weak` pin example 9 end to end. The
  negative fixtures are also honesty-corpus cases with `must_not_promote`
  (`fixtures/evidence-promotion-honesty-corpus/corpus.json`, ids
  `ts_effect_snapshot_*`).
- `unicode_json_update_flags_stay_medium`,
  `unicode_json_config_flag_separators_stay_medium` and
  `unicode_json_literal_escapes_keep_snapshot_credit` in
  `crates/ripr/src/analysis/language/typescript/tests/committed_snapshot_tests.rs`
  pin the #9951 command-decoding rule and escaped-literal controls.

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/committed_snapshot.rs`:
  `promote_committed_snapshots`, `committed_snapshot_file`,
  `runner_configs`, `joined_title`, `snapshot_key`, `literal_hint`,
  `snapshot_calls` and `mentions_update_key`.
- `crates/ripr/src/analysis/committed_source.rs`: the committed-history
  probe records snapshot inputs that differ from `HEAD`;
  `snapshot_inputs_differ_in` answers for one directory.
- `crates/ripr/src/analysis/language/router.rs`: `snapshot_input` names
  the files.
- `crates/ripr/src/analysis/language/typescript/mod.rs`: calls the
  promotion once per extracted test file.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `ts_changed_value_is_observed` (the effect-seam snapshot branch),
  `ts_snapshot_subject_is_owner_result`, `ts_identifier_uses_all`,
  `ts_single_declaration_uses`, `ts_receiver_is_constructed_once`,
  `ts_initializer_is_new_of`,
  `ts_identifier_is_absent`, `ts_use_is_declaration`,
  `ts_use_is_expect_argument` and `ts_use_is_member_call` implement rule 3.

## Metrics

- `typescript_committed_snapshot_mismatch`: acceptance examples whose
  observed reading differs from this spec. Target: zero.
