# RIPR-SPEC-0027: TypeScript Preview Static Facts

Status: accepted

## Problem

The TypeScript preview adapter must emit RIPR static facts from
TypeScript/JavaScript source without depending on `tsc`, the TypeScript
language server, or any runtime tooling. Syntax-first facts are the
contract; semantic enrichment is explicitly deferred.

This spec defines the per-language behavior the adapter must produce. The
language-neutral boundary, the router, the output metadata, the opt-in
posture, and the cross-language non-goals live in
[RIPR-SPEC-0026: Language adapter contract](RIPR-SPEC-0026-language-adapter-contract.md).
The proposal context is
[RIPR-PROP-0001: Multi-Language Adapter Preview](../proposals/RIPR-PROP-0001-multi-language-adapter-preview.md).

## Behavior

This accepted spec records the TypeScript-family preview contract. Campaign 27
implemented the first useful preview loop, and
[Lane 1 TypeScript Preview Completion](../lanes/LANE_1_TYPESCRIPT_PREVIEW_COMPLETION.md)
plus the
[TypeScript preview completion implementation plan](../../plans/typescript-preview-completion/implementation-plan.md)
track the remaining completion slices. Acceptance does not promote
TypeScript/JavaScript beyond opt-in preview and does not make preview evidence a
default gate, badge, baseline, or RIPR Zero input.

The TypeScript preview adapter is enabled by repo configuration:

```toml
[languages]
enabled = ["rust", "typescript"]
```

When enabled, it routes `*.ts`, `*.tsx`, `*.mts`, `*.cts`, `*.js`, `*.jsx`,
`*.mjs`, and `*.cjs` files. It emits
the same RIPR fact families as the Rust adapter. TypeScript files are labeled
`language = "typescript"` and JavaScript files are labeled
`language = "javascript"`; both use `language_status = "preview"`.
JavaScript uses the TypeScript-family adapter implementation, but it remains a
separately labeled JavaScript preview surface unless a future promotion packet
changes that support tier.

The adapter is syntax-first. It must not depend on `tsc`, type checking,
or a build graph. When syntax-first analysis cannot classify, the adapter
emits an explicit `static_limit_kind` instead of silently coercing to
`no_static_path`.

## Inputs

Source reads use a no-follow open followed by opened-handle regular-file
validation. On supported Linux and macOS targets the open is nonblocking, so
a file replaced with a FIFO between path inspection and open cannot wait for
a writer. Windows opens the reparse point itself and validates the handle;
other targets refuse the guarded open. The FIFO regression must bound its
child process and verify that the intended child test actually executed.

- TypeScript or JavaScript source files routed to this adapter.
- Diff spans inside those files.
- Repo configuration including `[languages] enabled` and any future
  TypeScript-specific options layered on top of this spec.

The adapter does not read `tsconfig.json`, `package.json` dependencies,
node_modules contents, generated declaration files, sourcemaps, or
runtime test output.

## TypeScript-Family Fact Vocabulary

TypeScript/JavaScript preview findings and repair packets use these bounded
fields when the adapter has enough syntax-first evidence to populate them:

| Field | Values |
| --- | --- |
| `language` | `typescript`, `javascript` |
| `language_status` | `preview` |
| `owner_kind` | `function`, `method`, `class_method`, `arrow_function`, `component`, `module_function` |
| `test_kind` | `jest_test`, `vitest_test`, `describe_block`, `table_test`, `unknown_test` |
| `assertion_kind` | `exact_value`, `error_path`, `async_resolve`, `async_reject`, `mock_interaction`, `snapshot_weak`, `smoke_weak` |
| `probe_kind` | `predicate`, `return_value`, `error_path`, `field_construction`, `call_side_effect`, `mock_interaction` |
| `static_limit_kind` | `dynamic_dispatch`, `metaprogramming`, `missing_import_graph`, `decorator_indirection`, `mocked_module`, `unsupported_syntax` |
| `repair_kind` | `add_boundary_assertion`, `add_exact_value_assertion`, `add_error_variant_assertion`, `add_mock_argument_assertion`, `strengthen_snapshot_oracle`, `name_static_limitation` |

Only `language`, `language_status`, `owner_kind`, and `static_limit_kind` are
currently language-adapter output fields in RIPR-SPEC-0026. The remaining
fields become public only through later output-schema or repair-packet PRs; they
must not be inferred by consumers before those PRs land.

## Owner Facts

Owners the adapter must recognise:

- `function` declarations (`function name(...) { ... }`)
- arrow functions assigned to a `const`/`let` (`const name = (...) => { ... }`)
- class declarations and class methods
- arrow functions written as an instance field of a top-level class
  (`handle = (...) => { ... }`, also `#handle`), read as a method of that
  class. Only in an ES module, and only when the field is the one function the
  name can hold: a `static`, decorated, `declare` or computed field, a name the
  class declares twice, and a field that the file assigns again (`x.handle =`,
  `this[key] =`, `Object.assign(this, ...)`) yield no owner and stay named by
  `typescript_owner_extraction_partial`. Such a field is a
  caller and a callee of the class's other members like a method, and what
  stands after the arrow of a one-line field is the value it returns
- exported and default-exported variants of the above
- top-level CommonJS assignment exports whose value is a function or arrow
  (#4545): `exports.NAME = ...` and `module.exports.NAME = ...` (owner
  `NAME`), `module.exports = function NAME(...)` or an arrow (the module's
  default-export owner, `NAME` or `default`), and static-identifier function
  properties of `module.exports = { ... }`; non-function values, computed or
  string-literal keys, compound or chained assignments, and nested
  assignments yield no owner; a name that more than one CommonJS export in
  the same file defines (`module.exports = { f }` then
  `module.exports.f = ...`) yields no owner for any of them
- React-ish component functions when obvious (named PascalCase function
  declarations or PascalCase arrow consts returning JSX)
- module-scope `const` initializers that participate in changed behavior
  (when a probe attaches to the initializer expression)

Owner kinds emitted in TypeScript/JavaScript preview facts:

- `function`, `method`, `class_method`, `arrow_function`, `component`,
  `module_function`.

## Test and Assertion Facts

Test discovery:

- `test(...)`, `it(...)`, and `describe(...)` blocks, including nested
  `describe` for hierarchical naming
- mocha BDD `specify(...)` and `context(...)`, and the mocha TDD / Vitest /
  `node:test` `suite(...)`, as test and describe roots with the same active
  modifiers (`.only`, `.concurrent`, `.sequential`); `.skip`, `xit`, and
  `xcontext` register nothing (#4548)
- a renamed registration alias the imports layer admits (`const { test: t } =
  require('node:test')`, `import { test as t }`): the alias registers like
  the direct spelling, bare or through an active modifier, with the same
  runner-source, shadowing, skip/todo-options and inactive-modifier fences
  (#10987). The namespace object's own name, a member read off it
  (`runner.test(...)`), and an aliased `.each` factory register nothing
  through this path, except that a default binding of a runner whose default
  export is its `test` function (`tape`, `ava`, `node:test`, `test`) is that
  function under any local name: `const check = require('tape')`,
  `import check = require('tape')` and `import check from 'ava'` register like
  `test` (#16431). Only the whole module (`require()`, import-equals) or an ES
  default import is that function: a CommonJS `{ default: check } =
  require('tape')`, with or without a fallback, reads a property that may be
  absent and stays unregistered, as do other runners' defaults (mocha,
  node-tap's namespace) and a local module's default. Such a default bound
  under a suite spelling (`const suite = require('tape')`,
  `import describe from 'tape'`) still runs its calls as tests, so a bare or
  active-modifier call through it (`suite(...)`, `suite.only(...)`, an awaited
  `await suite(...)`) registers a test, is not opened as a suite body and is
  not disclosed as a runner kind mismatch (#16436). A genuine named `suite` /
  `describe` import still opens its body, and a renamed named member under a
  suite spelling (`import { test as describe }`) stays unindexed and disclosed
- AVA's macro form, a named macro between the title and the callback
  (`test(name, macro, async (t) => {})`, `test(name, ns.macro, fn)`): the
  function third argument is the callback (#10964) for a root bound to AVA's `test`, and only an inline function; a macro without a
  function third argument stays argument 1
- an options object between the title and the callback
  (`it(name, { timeout }, fn)`, `describe(name, { concurrency }, fn)`); a
  trailing timeout (`test(name, fn, 5000)`) keeps argument 1 as the callback;
  an options object (before or after the callback) whose `skip` / `todo` /
  `fails` / Node `expectFailure` key holds anything but literal `false` /
  unshadowed global `undefined`, or that
  holds a spread, computed key, or method, registers nothing, exactly like
  `.skip`
- Node `expectFailure` and Vitest `fails` invert verification; TODO may
  execute while suppressing failure. Refusing their ordinary discriminator
  credit does not assert that their bodies never execute. An independent
  ordinary active test retains its evidence. Runner execution, selection and
  expected-failure matcher evaluation are not performed by this adapter.
- A registration's `undefined` option is refused when an explicit import,
  supported declaration (including named default exports) or enclosing
  suite/loop callback parameter or function name shadows that identifier.
  The bounded declaration walk includes names a nested block hoists out
  (`var` and, conservatively, function declarations) but not block-scoped
  `let`/`const`/`class` or catch/loop bindings, which end with their block.
  Ambient `declare` forms are erased before the test runs and do not shadow;
  unrelated function bodies and the test callback's own parameters do not shadow options
  evaluated before that callback runs. Literal `false` remains admitted.
  Runtime TypeScript enum/namespace/import-alias transformations and dynamic
  rebinding remain outside this bounded declaration check; native Node type
  stripping rejects those runtime TypeScript forms before test execution.
- a `describe` / `context` / `suite` whose title is not a string literal
  (`describe(Div.name, fn)`, a template literal): its body is walked and the
  suite is named by the computed-title placeholder `<computed title, line N>`
- Jest/Vitest `test.each`, `it.each`, and table-driven variants when
  syntactically identifiable
  - An inline generator function used as a row callback contributes no assertions.
    Calling it returns an iterator without executing its body. This also applies
    when the table cannot be resolved to literal rows (#14833).
  - An inline empty literal table (including erased TypeScript wrappers)
    registers no callback and contributes no test or descendant-suite evidence.
    Its dormant callback does not create a partial-extraction warning. Direct
    registrations in evaluated arguments, including comma-expression operands
    and directly invoked inline arrow or ordinary function bodies, remain
    disclosed. Creating or returning a function value does not execute its body;
    invoking a generator without advancing it leaves its body dormant. This
    bounded disclosure does not resolve named helper calls or evaluate arbitrary
    control flow.
    A single empty row `[[]]` remains active even when the callback has no parameters. This decision
    applies to the ordinary single-argument `.each(table)` form; extra arguments
    and nonliteral tables keep their existing unresolved behavior (#7596).
  - A tagged table (`` it.each`n | want ..` ``) of a global, `vitest` or
    `@jest/globals` runner is read as the array of row objects the runner builds
    from it (#21890): a first line of plain names, then rows that each hold one
    `${..}` per name, separated by `|`. A table of another shape (a missing
    cell, a comment line, a repeated name, a tab after a name) stays unindexed and disclosed.
  - An inline `describe.each` table is read as the `it.each` table of each test
    in the suite that names a row value (#21890) when its rows are plain literals, or arrays or objects
    of them, and only plain tests (`it("..", () => ..)`, also inside a nested
    `describe`) name a row value. Another statement of the suite may stay when
    it names none or is a skipped test. When a hook, a `const`, a helper or a
    test with its own parameter names one, when the suite writes a row value or
    declares its name again, uses `arguments`, or hands a row object on, the rows are not
    read: one test could then change what another reads, or a name could mean
    something other than the row.
- `test(...)`, `it(...)`, and `describe(...)` registered inside a `for`,
  `for...of`, or `for...in` loop body or a `.forEach(...)` callback, at file
  or `describe` level. The body is extracted once and relates to owners
  exactly as an ordinary test body does; the loop variables and callback
  parameters shadow every enclosing binding of the same name, including an
  imported owner or class name, so a call through a shadowing binding is not
  an owner call. A loop is walked only when it is known to run at least
  once: its iterable is a non-empty array or object literal,
  `Object.entries`/`keys`/`values` of one, or a `const` whose innermost
  binding in scope is a single declaration of one; a counted `for` needs a
  literal start and bound that admit the first iteration. A test inside any
  other loop (an empty, reassignable, imported or parameter iterable, a
  non-literal bound) could be credited without existing, so that loop is not
  walked and stays disclosed as `typescript_test_extraction_partial`, as does
  a `for...of`/`for...in` whose target is not a declaration.
- a computed title (a template literal with substitutions, a concatenation,
  an identifier) is never evaluated: the test is named by the enclosing
  `describe` names, the placeholder `<computed title, line N>`, and the line
  of the registration. A string literal or a substitution-free template keeps
  its text.
- a Vitest `test.for(rows)(title, fn)` / `it.for(rows)(title, fn)`
  registration whose root is a named `test` / `it` import from `vitest` and
  whose table is an inline literal table is indexed with one concrete case
  per row (#10760). A direct renamed Vitest import such as `test as spec`
  also owns `spec.for(rows)` when its binding is intact and unshadowed.
  The same inactive-option, empty-table and row-reading rules apply.
  The native boundary fixture at
  `crates/ripr/tests/fixtures/vitest_for_boundary` records the original and
  changed Vitest outcomes. Its CLI/JSON/MCP regression checks the same
  saved edit through each surface. Vitest passes each row whole as the
  callback's first argument, so the row binding is read from that parameter only: plain
  array destructuring whose element count equals every row's length, a
  plain identifier over a table of literal scalars, a plain identifier read
  only as `row[<digit index>]` over array rows, or no parameter. The second
  parameter is the `TestContext`: exactly `{ expect }` supplies the runner
  `expect` unless the body re-declares it or writes to it. A named context
  can go unused, or it can supply one synchronous assertion of the form
  `ctx.expect(owner(input)).toBe(expected)` through an intact Vitest import.
  The direct `toEqual` and `toStrictEqual` forms also use the existing row and
  equality readers. A skip, a reassignment, an escaped receiver or a nested
  callback withholds the test. Spreading the context into a copy also
  withholds the test because the copy can still call the runner's `skip()`.
  Any other `.for` registration (a global `test`, a variable, object or
  spread table, defaulted, rest or extra destructured parameters, an
  `.each`-style `(a, b)` parameter list, another use of a named context) is not
  indexed, and an active, non-empty, non-skipped one is disclosed as the
  `test.for registration` shape of `typescript_test_extraction_partial`
  instead of being silently lost; an empty table, a skip option and an
  unrelated `.for` helper are not (#10757).
- a registration the extractor drops makes the analysis partial
  (`typescript_test_extraction_partial`) only when a test in that file can be
  related to the diff. The test index is workspace-wide, so the disclosure is
  consulted only when a finding was classified against it, and then only for a
  dropped-registration file whose local import closure reaches a changed file
  or contains the name of a changed file's owner. The closure follows relative
  imports, `export ... from`, `require`, `import()` and `mock` calls (also
  spelled with whitespace or comments before the parenthesis), resolving
  `./x.js` to `x.ts`. Anything the scan cannot follow keeps the disclosure: an
  unresolved relative import, a computed `import()` / `require()`,
  `import.meta.glob` / `require.context` / `createRequire`, a bare specifier a
  tsconfig path, workspace package or the root package name could resolve
  (a self-import follows the adapter's resolver, then `package.json` `exports`
  targets that are indexed sources; an unscanned build output relates nothing,
  and a missing entry, pattern or absent `exports` keeps the gap), a
  `~`, `#`, `$`, `/` or `@/` specifier, a `baseUrl`, `rootDirs`, an `extends`
  chain that is an npm package base, unreadable, or declares `paths`,
  `baseUrl` or `rootDirs` (a workspace-relative chain without them does not
  remap; JSONC keys are decoded), a project `references` entry the scan does
  not visit, a `paths` in the root config that did not load, any bundler,
  transpiler or test-runner config that declares an `alias` key (a
  hyphenated lint-rule name such as `no-this-alias` does not) or module
  directory, a Rust change related through the Bun
  bridge, and a closure over 400 files. A nested package tsconfig that
  declares `paths` or an unvisited `extends` remaps only files beneath its own
  directory: a closure that reaches one keeps the gap, other gap files stay
  scoped. The conditional
  assertion credit and owner-extraction disclosures keep their own scopes.
- a symlink or junction the walk does not follow is counted for
  `typescript_workspace_links_skipped` / `typescript_repo_links_skipped`
  (#10614) unless it is a link to an existing regular file whose own name the
  adapter would not index (a docs `index.md -> README.md`): the walk indexes by
  the entry's own path, so such a link hides no test or source. A directory
  link is not counted either when it aliases a directory the walk already
  visits (#10829): its canonical target is a listable directory inside the
  canonical root with no excluded component (`.tools/skills ->
  ../.agent/skills`), so its files are indexed at their real path, unless an
  indexed file reaches it (#10829, #10899): a string or template literal (decoded, so
  `'..\u002falias/sum'` counts) that is a relative specifier (`./x`, `../x`)
  resolving lexically from the importing file's directory to the link or a path
  beneath it (`../alias/sum` with `alias -> src`, `'../my lib/sum'`) names a path
  the walk never indexes, so the alias is counted. The specifier is resolved
  rather than matched by characters, so the link's real target spelled by prose,
  a comment or a bare string is not an import through it. An absolute-looking
  literal counts when it spells `/<link name>` as a component; an unreadable or
  oversized indexed file counts; so does a file that does not parse cleanly and
  has `/<link name>` in its text or a `\u`, `\x` or octal escape. A directory link that leaves the root, points into an excluded directory or at a
  directory the walk cannot list, a source-named link, a dangling link and a
  link whose target cannot be read stay counted.
- a file named `*.d.ts`, `*.d.mts` or `*.d.cts` is parsed as a TypeScript
  declaration file (#10812): its top-level declarations are ambient, so
  `export const x: T;` is not a parse error there. The same text in an
  ordinary `.ts` file, and any real syntax error in a declaration file, stay
  disclosed as `language_scope_unsupported`.
- top-level `expect(...)` calls when paired with a `test`/`it` block
- exported test files matched by configured patterns (default:
  `*.test.ts`, `*.test.tsx`, `*.spec.ts`, `*.spec.tsx`, and the
  corresponding `.js`/`.jsx` variants). Every routed source extension
  participates, so the modern ESM/CJS suffixes `.mts`, `.cts`, `.mjs`, and
  `.cjs` are test files by the same `.test`/`.spec` convention rather than
  an unrouted gap.
- a `*.test-d.*` or `*.spec-d.*` type test (`tsd`, Vitest `--typecheck`) is a
  test file, so an edit inside one gives no finding (#8536). It is compiled and
  never run, so it is not a related test of a runtime change (#21818): with a
  running test beside it only that test is named, and with type tests alone the
  finding is `no_static_path`.
- files that only a type checker reads (#21412) are not test files, and a
  change in one gets no finding because nothing runs it. They are sources under
  tsd's default directory `test-d/` and the common variants (`test-dts/`,
  `dts-test/`, `type-tests/`, `typetests/`, `__typetests__/`), and an
  `errors.ts` or `errors.tsx` that holds a line starting with `// THROWS `, the
  comment `check-dts` reads. A `test()` or `expect()` in one earns no credit,
  since no runner is known to collect it. A file that any workspace file
  outside this group may import stays a production file. An import that cannot
  be resolved counts when its last segment names the file (`@/errors`), or when
  it has no path (`#errors`, `@err`) and is neither a declared dependency nor a
  Node built-in; a computed load counts for every such file in its package. A
  pathless name and a package name count only where the parsed file imports
  them, and a computed load inside a comment does not count. A workspace that was not read completely keeps every finding.

Assertions / oracles the adapter must recognise:

- `expect(actual).toBe(expected)` and `.toEqual` / `.toStrictEqual` â†’
  exact-value oracle
- bare `expect(...).toThrow()` / `.rejects.toThrow()` â†’ broad
  error-path oracle
- literal `expect(...).toThrow("...")` / `.rejects.toThrow("...")`
  and safe `.rejects.toMatchObject({ ... })` payloads â†’ exact
  error-variant oracle
- `expect(...).resolves.toBe(...)` â†’ async-aware exact-value oracle
- `expect(mockFn).toHaveBeenCalledWith(...)` and `toHaveBeenCalledTimes`
  â†’ side-effect/call oracle
- `expect(...).toMatchSnapshot()` and `.toMatchInlineSnapshot()` â†’
  snapshot oracle (medium; never `exposed` by itself; static-limited by
  `typescript_snapshot_discriminator_unresolved`)
- bare `expect(actual).toBeTruthy()` / `toBeFalsy()` /
  `toBeDefined()` â†’ smoke oracle
- assertion libraries reached through a binding the test file imports from
  `assert`, `node:assert`, `assert/strict`, `node:assert/strict`, or `chai`
  (ESM import, top-level `require(...)`, or `require('chai').expect`; #4547):
  `assert.strictEqual` / `deepStrictEqual` â†’ exact-value oracle; `equal` /
  `deepEqual` â†’ exact-value only in strict mode (bound from `assert/strict`,
  `node:assert/strict`, or the `strict` export) and relational under legacy
  `node:assert`, whose `==` comparison is loose; chai `assert.equal` (loose
  `==`) â†’ relational and chai `assert.deepEqual` (strict deep equality) â†’
  exact-value; `notStrictEqual` / `notDeepStrictEqual` / `notEqual` /
  `notDeepEqual` / `match`, `node:assert` `doesNotMatch`, and chai `notMatch`
  / `include` / `notInclude` / `lengthOf` â†’ relational; chai
  `isTrue` / `isFalse` / `isNull` / `isUndefined` â†’ exact-value of the value
  they name; `ok`, chai `isOk` / `isNotOk` / `isDefined`,
  and the bare callable `assert(value)` â†’ smoke; `throws` / `doesNotThrow`
  and `node:assert` `rejects` / `doesNotReject` â†’ broad error-path oracle. A
  method the bound API does not have (a chai-only method on `node:assert`, or
  the reverse) is not credited. A named method import (`strictEqual(a, b)`)
  maps the same way as the module it comes from. A binding re-declared in the
  test body, as a test or describe callback parameter, or in an enclosing
  describe body is shadowed and not credited; a first test-callback
  parameter with that name is not read as an AVA / tape receiver either.
  chai
  `expect(x).to.equal(y)` / `.to.eql(y)` /
  `.to.deep.equal(y)` â†’ exact-value (relational under `.not`);
  `.to.be.true` / `.false` / `.null` / `.undefined` â†’ exact-value of the value
  they name; `.ok` â†’ smoke;
  `.to.throw(...)` â†’ broad error; `.include` / `.contain` / `.match` /
  `.above` / `.below` / `.lengthOf` â†’ relational. The observed expression is
  the first (actual) argument. A same-named local helper and a Jest/Vitest
  `expect` are never read as these libraries, and unrecognised methods or
  chain words are not credited

The 0.8.1 Bun UB advisory lane also permits internal, evidence-only
TypeScript facts for the configured Bun bridge calibration routes: syntactic
`SharedArrayBuffer` construction, resizable `ArrayBuffer` construction through
`maxByteLength`, `ArrayBuffer.resize(...)`, typed-array/DataView views,
view-backed `Blob(...)` input, `blob.arrayBuffer()` observers, stable byte/text
assertions, weak byte/text smoke or snapshot oracles, byte/text read-only
mentions without assertions, and `maxByteLength` mention-only controls. A
bounded internal Bun Blob bridge profile may combine those facts into
evidence-only `configured_hint` / `bridge_unknown` advisory lines for
`Blob::from_js_without_defer_gc`, `copy_to_unshared`, and
`MarkdownObject::to_string` owners, together with their configured Rust
boundaries. A bounded cross-language preview projection may surface one
coherent configured profile in the advisory
TypeScript preview card as `rust_ungripped_ts_discriminated`,
`rust_ungripped_ts_missing_discriminator`, `ts_mention_not_observer`, or
`bridge_unknown` state for the selected configured Bun route. When multiple
profiles share related evidence, the card must keep the hint, verdict, grip,
and placement from one profile rather than mix fields across profiles.
Missing-discriminator Bun bridge findings must fail closed as
`cross_language_oracle_visibility_unresolved` until the binding route, external
callsite, and external oracle are proven; their suggested test file remains
`not_applicable` instead of selecting a TypeScript or Rust repair target. These
facts, bridge hints, limitation routes, and card fields do not promote
TypeScript preview evidence into repair packets, generated tests, source edits,
gates, badges, baselines, RIPR Zero, or support-tier claims.
Repositories may opt into a Bun stable-byte review profile with
`[profiles.bun_ub]` in `ripr.toml`; that profile records TypeScript-family
`test_roots` and a repo-relative `bridge_hints` file for advisory operator
workflow only. The profile does not enable TypeScript by itself, does not add a
separate `javascript` language key, and does not execute `tsc`, `tsserver`,
Bun/Jest/Vitest, mutation, generated tests, source edits, gates, badges,
baselines, RIPR Zero, or support-tier promotion.

Related-test heuristics mirror the Rust adapter: changed-owner name match,
import-reference match, file-path proximity, and call-graph proximity at
the syntax level. Direct owner-call matches must be token-aware: a top-level
function owner can match `applyDiscount(...)`, but string/comment mentions and
arbitrary object-method calls such as `order.applyDiscount(...)` must not make
the test related. Method owners may use a bounded receiver relation only when
the test constructs a local receiver with `new ClassName(...)` or a named import
alias for that class and then calls `receiver.method(...)`. Static class-method
owners may use a bounded direct class member relation only when the test calls
`ClassName.method(...)` through the same-file class name or an unshadowed named
import alias. Dependency injection, mocked modules, prototype aliases,
namespace chains, and dynamic property access remain advisory or unsupported.

A test file's `let`/`var` binding declared once with no initializer, and
written only by plain `=` assignments of one literal `require('<path>')`
(the Jest `beforeEach(() => { jest.resetModules(); P = require('../index'); })`
pattern), is a namespace binding of that module like
`const P = require('../index')`, so `P.check(...)` relates to the module's
`check` (#17781). Any other write of the name (another module, a stub object,
a computed path, `||=`, an update, a destructuring target, or a write through
a type wrapper) leaves it unbound, and so does any second binding of the
name anywhere in the file (a function or arrow parameter, an inner
declaration, a catch parameter), because the write may land on that shadow
and leave the top-level binding unset. Fixtures:
`javascript_hook_require_binding_linked` and the control
`javascript_hook_require_binding_restubbed`.

A top-level function owner may also relate through a same-module entry: an
exported name of the owner's module whose code reaches the owner within three
call edges. An edge is a bare call to a top-level declaration name, and only
when every mention of that name in the enclosing function is a bare call: a
parameter (plain, destructured, or of a nested callback), a local
declaration, an assignment or a value use may rebind it, so no edge is
recorded. A function's own edges exclude the functions it directly returns.
A value built by a same-module factory (`export const defu = createDefu()`,
with `as`/`satisfies`/non-null/parentheses stripped) calls what the factory's
directly returned function calls, checked against the factory's whole text so
a captured factory parameter or local shadows too; calling the factory itself
does not reach them, and a factory imported from another module is not
followed. Named, listed (`export { local as name }`) and default exports,
including an anonymous default function or arrow, count; type-only exports and
re-exports from other modules do not. The test's call of
the entry must pass every identity gate a direct or imported owner call does.
The relation is `helper_owner_call` with `medium` confidence and is admitted
only when no owner-call, import-call, receiver, class-method, module-observer,
or re-export relation exists, so it never mixes with a relation that calls the
owner. Reach only through entries is never `exposed`, with one exception below. When the strongest
related oracle is exact, the entry's own code may or may not carry the owner's
effect to the assertion, so the finding is `static_unknown` (reach `yes`,
stop reason `propagation_evidence_unknown`, no repair packet) rather than an
actionable gap; when the oracle is weak it stays `weakly_exposed`, because the
missing stronger assertion is actionable on any reach. The missing-evidence line
names the entries the related tests call (#9290). An entry exported as
default is recorded under the name `default` only, so the line names it by the
file that exports it ("the default export of `src/v3.ts`"), or as the module's default
export when it is in the owner's own module (#18993).

The exception (#20531) is an edit of the literal in `const NAME = <literal>;`
read by an exported synchronous function or arrow of the same module whose body
is one returned expression over plain required parameters and `NAME`. That
expression is evaluated on the literal call arguments with the old and with the
new value. When an exact assertion on the whole result holds for exactly one of
the two, the finding is `exposed`. When every strong assertion of every related
test is evaluated this way and none tells the values apart, the finding is
`weakly_exposed` and asks for an input that does. A mock in the test file, a
default or destructured parameter, another module value in the expression, a
non-literal argument or expected value, or a shadowed import keeps
`static_unknown`.

A test is related to an owner only when the test references the owner. When
no owner-call, import-call, receiver, class-method, module-observer, or
re-export relation exists, the same-stem, `describe(...)`-name, and
test-name heuristics may relate a test only if its body references the owner
without a recognized call shape: the bare owner identifier outside comments,
strings, object-literal keys, and member positions and not shadowed by a
local declaration; a named-import local of the owner; or a namespace member
`ns.owner` whose import resolves to the owner module. Such a link stays
`weakly_exposed` with `actionability_category = ambiguous_related_test`. A
test that only names the owner in its title, its `describe(...)` title, or its
file stem, or that only calls a sibling owner from the same module that is not
a same-module entry reaching the owner, is not related: when no test references the owner, the finding is `no_static_path`
with reach `no` and the missing reference named (`No test references
\`owner(\``).

Extraction-gap objects keep the selected file and source line. Their internal
single-line source snippets normalize whitespace across the complete half-open source
span before applying an 80-Unicode-scalar display bound. Snippets that fit are
complete; overflow retains 77 scalars followed by `...`. Raw indentation and
CRLF line endings must not consume the display bound or hide truncation. These
snippets also populate named limitation rationale strings; the current public
`AnalysisLimitation` detail still discloses only shape and source location.

## Probe Facts

Probes the adapter must generate (syntax-first):

- predicate probes for changed `if`/`else if`/ternary boundary conditions
- return-value probes for changed `return` and tail expressions
- return-value probes for a changed column-zero module scalar constant
  (`[export ]const NAME[: Type] = <literal>;`, where the literal is a JavaScript
  numeric literal (decimal with fraction and exponent, `0x`/`0o`/`0b`, `_`
  separators, `n` suffix), `true`, `false`, `null` or one quoted
  string without `${}` or a second unescaped quote). A computed, structured,
  indented or multi-declarator initializer keeps the unrecognised shape.
  Identifiers match tests by Unicode alphanumerics, not ASCII only
  A related test whose assertion compares the bare constant to the very literal
  the edit wrote passes on the edit, so the finding reads `weakly_exposed`
  rather than `exposed` (quote style is ignored)
- error-path probes for changed `throw` statements and `try`/`catch`/
  `Promise.reject` shapes
- field probes for changed object-literal or class-field assignments
- call probes for changed function and method calls including changes to
  arguments
- mock-interaction probes for changed call surfaces against identifiers
  resolved through a syntactic `vi.fn()` / `jest.fn()` initializer

A changed line whose old and new text differ only in a trailing `//` comment or
in trailing whitespace emits no probe (#10706): the statement runs identically,
so no gap id or discriminator can embed the comment text. The executable text
of both lines, semicolon included, must be equal and both lines must split into
code and comment reliably; a changed token, a dropped semicolon, a changed
indentation, a `//` inside a string, a line inside a template literal, block
comment, line-continued string or JSX text that crosses a line break, and a
file that does not parse all keep the probe.

Added lines that are blank, comment-only, or punctuation-only (`}`, `});`,
`)`) produce no probe. Neither do lines inside a top-level ambient
declaration found in the parsed syntax tree (`declare function`,
`export declare const`, `declare module 'x' { ... }`, `declare global`), or
any line of a `.d.ts`/`.d.mts`/`.d.cts` declaration file: these are type-only
and erased at compile time. Declaration files still count as changed files.
`declare` used as a runtime identifier, or at the start of a template-literal
line, is still probed. The added lines of a signature without a body in a
TypeScript file produce no probe either (#21212): an overload, an abstract
method or property, or a `declare` field. They are found in the syntax tree of
the whole file. A member with a decorator or a computed key, a line that also
holds other code, and a line whose removed counterpart is neither such a
signature nor a function header keep their probe. A plain field without an
initializer stays probed, since it is defined on the instance.
An unrecognised line keeps the non-specific predicate
fallback and is never classified `exposed`. The fallback is an analysis
choice, not a claim that a condition changed: when the unrecognised line is a
plain single-name `const`/`let`/`var` declaration (with at most a simple type
annotation) whose statement ends on the line with `;`, with balanced brackets,
and whose initializer, read outside quoted text, carries no `<` or `>`
(comparisons, generics and casts alike), `=`, `!`, `?` other than optional
chaining, `&&`, `||`, `;`, `in`, `instanceof`, `typeof`, `function`, `await`
or `yield`, no comment and no template interpolation `${`, with any run of
whitespace read as one space and brackets spaced out, so `typeof(value)` and
`key in(obj)` are refused like their spaced forms
(`const desc = Object.getOwnPropertyDescriptor(raw, key);`). A leading
`export` is allowed. A line
without the closing `;` may continue into a condition on the next line and
keeps the fallback presentation. When the line qualifies, the finding presents
family `return_value` and delta `value` instead (#14381). Every analysis
decision still reads the fallback shape, so classification, credit, oracle
admission and gates do not move, and the finding keeps its
`probe_fact: ambiguous_fallback` evidence.

A changed line whose in-place removed counterpart differs only in erased
TypeScript type syntax also produces no probe (#4282). Both sides must parse
as a single-line function, method, or variable declaration, and their runtime
parts must match exactly: names, parameter patterns, default values, parameter
properties, `async`/generator, export shape, and body or initializer text. A
line with a decorator, a constructor line, and a method line in a file that
uses decorators keep their probe: under `emitDecoratorMetadata` decorated
parameter and return types are emitted as runtime metadata. Return types, parameter and variable annotations, optional
markers, generic parameter lists, and `this` parameters are ignored. The next
two paragraphs cover lines that are only part of a signature or a type.

The same holds for a line inside a type that is wrapped over several lines
(`Omit<`, the key list, `>`), when the whole line belongs to an erased type both
before and after the change. A file with a decorator, and a file of which either
version does not parse, keep the finding. The finding also stays when code in the same
top-level statement changed on a line that gets no finding: when
`} = { k: 4 },` becomes `},`, the default is gone and the type's line is the
only one that can say so.

A changed block of a TypeScript file whose old and new lines differ only in
erased type syntax produces no probe either, whatever number of lines the
signature or type takes (#20445). The old and the new file are both parsed
whole, and type annotations, the `?` of an optional parameter, type parameter
declarations, and `as`, `satisfies` and `!` on an expression are dropped. The
code left on the block's lines must then be equal, so a union member on its
own line counts and a default value beside a changed type does not. Inside a
function's signature the line breaks and the trailing comma may also differ,
because a longer type makes a formatter wrap it. Every probe is kept in a
statement where other code changed without a finding of its own, in a
JavaScript file, in a file with a decorator on either side, when a side does
not parse, and when only the type arguments of a call changed
(`make<A>()` to `make<B>()`): compiler plugins turn those into runtime values.

The opening line of a new function, method, or arrow owner (an added line with
no removed counterpart, starting an owner whose span holds another added,
probe-eligible line) produces no probe: its behavior is carried by the body
lines. A default value, destructuring default, parameter property, computed
key, decorator, constructor, one-line body, or changed signature keeps its
probe. The same holds for a signature wrapped over several added lines
(#14097), read as a whole. There a comment line does not count, whatever it
holds, and a line that is a whole parameter with a default value
(`limit = 10,`) keeps its probe while the other lines lose theirs (#21212). A
default value that spans lines keeps every line of the signature probed.

An added line that replaced nothing gets no finding of its own when all it
holds is one of these (#21212):

- type syntax: an annotation, a type parameter list, a type alias, an
  interface, or a function without a body. A file with a decorator keeps
  these findings, because decorator metadata can emit types;
- static JSX (tags, text and literal attributes) below the first line of an
  element whose first line is also new;
- the opening of a statement whose content starts on a later line, when the
  next line that still holds code is new too: `return (`, `const total =`,
  `} else {`, `=> {`. When that code is old, the new line moved it, and keeps
  its finding. An empty value (`[]`, `{}`, `() => []`) is not an opening.

The first line of a new element, every line with an expression or a spread
attribute, and every added parameter keep their finding. A file that does not
parse, or whose line differs from the diff, keeps all of them.

A changed predicate is `exposed` only when a strong, family-matching
assertion's observed expression (`expect(<expr>)`) calls the owner at the
changed boundary: an argument carries the literal operand (`total >= 50` needs
a call such as `shippingFee(50)`), or, when neither operand is a literal, the
call passes two identical arguments or an object-literal argument binds both
operands to the same value. An object field counts only when its member is the
last one that can set it: a later spread, computed key, accessor, shorthand or
duplicate replaces the value the function receives (#20808).
Predicates without a comparable boundary (such as
`Number.isNaN(n)`) and boundaries reached only through locals or computed
values stay `weakly_exposed`; the literal or operand-pair boundary becomes the
missing discriminator when one is known.

A `function` opened and closed on the changed line is read by its body
(#11487, #17361). So is a class or object method whose one-line body is a single
`return` of a `<`, `<=`, `>` or `>=` comparison of two simple operands (#21726).
Every other one-line method keeps its parsed shape, and so does one with a
comment after its closing brace, a return type written with braces, or an arrow
type among its type parameters.

A changed return names the missing check `return value == <expression>`. An
expression whose top-level operator binds no tighter than `==` (comparison,
equality, bitwise, logical, nullish, conditional, assignment, arrow, comma,
`in` or `instanceof`) is wrapped in one pair of parentheses, so the check reads
as the returned expression (`return value == (min <= v && v <= max)`) rather
than a regrouped one (#18993). The first line of a multi-line return, which
ends in an operator, keeps its text.

The named boundary is the comparison the edit changed (#10399). On a compound
condition (`a > b || c >= d`) the adapter compares parser-owned tokens of the old and new line and reads
the boundary from the one condition-level comparison whose tokens differ,
never from a neighbouring comparison on the same line. Literal and comment
contents, callback bodies, call arguments, computed access and type syntax do
not supply comparison sites. Unsupported operands and malformed old or new
syntax retain refusal; whitespace/comment-only edits name no boundary. When the edit
touches no comparison (an operand such as `isDone ||` is removed), touches
several, or the line cannot be tokenized, the changed operator cannot be
located unambiguously, so no boundary is named: no `missing_discriminator`,
and the limitation reports that the changed line has no statically comparable
predicate boundary. An added line with several comparisons is likewise
unlabeled. The selected comparison and full changed source line retain separate
identities: expected-side branch checks must still find the original owner line,
so narrowing a label cannot credit an expectation that matches neither outcome.
The module-bound boundary-input and boundary-parameters facts likewise keep
reading the full changed source line rather than the selected text: their
whole-side and verbatim-line gates need the source line's statement context and
line identity, so a fact stays available on a compound line whose single
comparison sits next to the statement opening (`if (total > 100 && ready) {`)
and refuses on narrowed text alone or on a line holding several comparisons.
When the comparison opens a continuation line, the operand must also start
there in the owner's parsed expression. For example, `return base +` followed
by `a > 60` compares the sum. A test calling a recursive owner can also reach
the comparison with different inputs inside that call. An off-boundary argument
written in the test supplies no missing boundary case for such an owner (#18223).
A function or arrow owner is not such an owner when every value use of its name
is a `key: name` or shorthand property of an object literal that the owner itself
returns, and nothing in the owner can read the property back (#20486): `this`
appears only as the object of a member that is neither a stored key, the owner's
name nor the callee of a call, and no `eval` or `super` appears. A `then` or
`__proto__` key, a computed key, an async or generator owner, a method owner, and
a related test that reads a stored key (a `.key` member, a quoted key, a
renaming destructure) keep the recursive reading. An owner that hands `this` to
another function also keeps it, because that function is not followed.
Two mentions run nothing and do not count: the name of a function declared inside
the owner (`return function bodyLimit(c, next) { .. }`), and the only argument of
`assertInInjectionContext(..)` imported from `@angular/core`, which reads the name
for its error text (#20486).
Returned-ternary arm edits retain their sole condition boundary only when the
condition tokens are unchanged.

Clause-level selection on `&&` / `||` / `??` conditions is decided by the parse
tree, not by token order, so `a && b > 1 || c` and `a || b > 1 && c` each name
`b == 1` when only that comparison's tokens changed (#11196). A reordered or
removed clause, a moved parenthesis, a swapped
logical operator, an edit to a non-comparison clause, a clause quoted in a
string or template literal, and a clause with a call, computed or nullish
operand each name no boundary. A clause is withheld (#11442) when more than one token is replaced on either
side of the edit inside it, or when the edit added a comparison clause, because
neither can be steered to one discriminator. The one exception is a pure
operand swap, which must be the whole edit: the same operands exchanged around
the one comparison operator, which becomes its mirror (`>` with `<`, `>=` with
`<=`, unchanged for `==`, `===`, `!=` and `!==`), with every token outside that
comparison identical at the same index and the token count unchanged. That is
the same boundary written the other way round and is still named; a swap plus
any other edit in the line, and exchanging operands without mirroring the
operator, are withheld. The named clause is a boundary fact only: under
`&&` it is observable when the other clauses hold, so it never claims that a
test can drive that clause independently. A related call's boundary input
therefore witnesses a clause of a top-level `&&` condition only when every other
clause is statically known to hold at that call, and a clause of a top-level
`||` condition only when every other clause is known to fail (#19510). A clause
is known from a literal argument at an owner parameter's position: a bare
boolean parameter or its `!` negation with a `true` or `false` argument, or a
parameter, its `typeof` or the `.length` of a string argument compared with a
number, string or boolean literal of the same kind, or
`Number.isInteger`, `isSafeInteger`, `isFinite` or `isNaN` of such a parameter
when the owner text does not rebind `Number`. A clause wrapped whole in
parentheses is read as the clause. Everything else is unknown and withholds the
witness: a mixed `&&` / `||` condition, a group around several clauses, a
conditional expression whose test holds a join, `??`, a template or comment
among the clauses, a derived local, call, property read or non-literal
argument, a spread, a missing argument, an owner with no parameter facts, a
parameter the owner text rebinds in a spelling the scan reads (an assignment
operator after the name or after a pattern that names it, `++` / `--`, a
declaration, loop head, `catch` or inner-function parameter of the same name),
a clause on its own line whose neighbouring code line carries the join, an
owner text whose scan ends inside an open string, template or comment or
finds a string or regex literal running into a line break (JSX text such as
`<p>don't</p>` reads that way), and a
joined condition that is not the test of an `if` / `while` or the value of a
`return` or expression arrow. A single-clause condition is unchanged: `&&` or `||`
spelled only inside a string, comment, regex literal or the branch of a
conditional expression is not a join. The scan is textual, so a rebinding it
cannot read (a comment between the name and `=`, a non-null, `as` or
`satisfies` target, a unicode-escaped name, `eval`, a `;` inside a
destructuring default, a patched `Number` method, a regex literal right
after `<` or a `/>` regex after `}`, which read as JSX tags) and a `return a && b` value,
which is not a predicate boundary, keep the reading they have without this
rule.
`crates/ripr/tests/typescript_clause_boundary_witness.rs` checks both joins.

For an inserted numeric return guard (#21930), distinguish guard entry from a changed
result. Inserting `if (v < 0) return 0;` before `return v * 2;` leaves zero unchanged.
The preview suggests -1 and also credits a separating assertion at -8. If the old
return was `v + 1`, -1 enters but both versions return zero. The example moves to -2.

For advice the diff must add just this guard before the only return in the same
directly exported synchronous function or block arrow with one plain parameter.
Reconstruct the previous module. Allow blank lines, comments and inert sibling edits.
Ambiguous exports, reassignments and other exits cannot supply this proof.
Compare that parameter to a finite decimal literal on either side of `<`, `<=`, `>`
or `>=`. At an integer bound try it and two integers either side for a plain number.
For a numeric literal type or union try only explicit integer members among the
first 64. Withhold examples for unknown call signatures. Require a safe integer
that enters the guard and yields distinct finite results in the safe range.
Opposite signs of zero alone never count.

Evaluate actual assertions separately. A direct call checked by `toBe`, `toEqual` or
`toStrictEqual` must compare the whole result to a numeric literal matching exactly
one version. The callback may store the input or result in a local `const`. Earlier
checks must pass on both versions. A before or around hook that could skip or fail
first leaves the assertion unconfirmed. Include runner globals, namespace and
awaited imports, and hooks in the bounded setup-file walk even without mocks.
The independent literal reader (#12459) can credit a single direct check with
string input or nonnumeric result only if it proves entry and excludes the asserted
value on every other exit and in the old function. It supplies no example or repair.

Credit the predicate and return separately. A nested exit can preclude a witness.
For a method, separate export list, awaited async call, multiple arguments or a
stored old result, a verified split can preserve return evidence alone. Identify
the separating assertion. Lengths, indexed reads, fields and existing comparisons
keep their own rules, including threshold changes that also add braces.

Suggest only a new call. Existing checks must pass both versions. An unresolved
input, indirect check, captured callee, possible alias or stored result can hide
a duplicate anywhere in the test file. Grouping, signs and erased annotations
preserve input values. A grouped matcher stays unresolved (#7647). A different
import alone cannot fill the gap. Both signs of zero count as one proposed input.
Only the predicate can receive a validated packet. Leave `expected` open.
Compact agent explain keeps that missing input even beside a different exact check.
An unentered return ranked first can name the same input in its next step.
See `crates/ripr/tests/typescript_related_test_reports/added_guard.rs`.

When an existing numeric guard gains or loses braces (#22501), a line match
can pair the inline statement with either the condition or its return. Count
one current predicate when the only edit in the file replaces that inline
statement with a three-line guard or the reverse, both parsed arms return the
same numeric literal, and the fall-through is unchanged. This rule requires
a directly exported synchronous function or block arrow with one plain
parameter. Each guard must compare that parameter with another operand
using an ordering operator. Keep the parsed guard visible after one or
more leading block comments on the same line. Comments can be adjacent
or separated by JavaScript whitespace, including U+FEFF. A commented
header may carry a missing input without a repair packet. An edited
return or a second edit keeps its own analysis.

Use the actual conditions of both revisions and the assertion checks above.
For a real assertion each bound can also be a pure numeric constant
expression, such as `5 + 5`, evaluated without bindings. A repair example
still needs two supported decimal literals. An earlier statement, an
unsafe number, a call or an unevaluated tail can leave the comparison
unresolved. None makes the unchanged arm an independent edit.
For `v > 10` becoming `v > 11`, a test at 12 takes the same exit twice.
A test at 11 can distinguish the two returns. For `v >= 10` becoming
`v >= 11`, the separating integer is 10. Only a moved limit on a braced
header with the same operator and operand order can supply a repair example.
Keep the expected value open and withhold the example if the returns agree.
See `crates/ripr/tests/typescript_related_test_reports/guard_reflow.rs`.

A constant-only edit (#18978) keeps the operator and the non-constant side of
the selected comparison and replaces a literal constant (`x > 5` to `x > 4`,
`=== false` to `=== true`, `=== "replace"` to `=== "add"`). The old and new
code may agree at the new constant, so the boundary is read from both lines. For
an ordering comparison of two unsigned decimal constants the answer changes on
the half-open range between them (`(min, max]` for `>` and `<=`, `[min, max)`
for `>=` and `<`, mirrored for a constant on the left), and its included end,
always one of the two constants, is the named boundary and the only witnessing
literal (`x > 5` to `x > 4` names `x == 5`). For an equality either the old or the
new value can flip the comparison. The new value is named. The
module boundary-input fact is re-pointed at the end only when the range holds
exactly one integer; otherwise it is dropped, so a test at another input in the
range is never read as off the boundary. A negative, non-decimal or
non-numeric ordering constant names no boundary. A `.length` member of an
array parameter reads an array-literal argument's element count; a spread, a
hole, a comment or a slash (a regular expression may hold a comma) reads no
count. In a line with a logical operator (`x > 4 && enabled`) the clause's
boundary is named but no call input witnesses it and no module fact is kept:
another clause can keep both versions' answers equal, and a call's other
arguments are not read (#19510). The boundary is withheld, never named from
the other constant, when another line of the file was also edited
(a changed branch result can make both versions return alike), and for a loose
`==`/`!=` edit unless both constants are numbers or both are strings (`x == 0`
and `x == false` decide alike).

For one replaced predicate line (#22431), reaching the boundary is only
part of the check. When both versions can be evaluated on the asserted
call, an exact primitive assertion earns no credit if neither returns the
expected value or the assertion expects a promise from a plain result.
At an input derived from a changed constant, returning the expected value
on both versions also earns no credit. A rewrite such as `x >= 11` to
`11 <= x` keeps the same boundary. A passing assertion at 11 can still
distinguish inclusion from exclusion of that point.

Comparing a wrapped promise directly to a primitive fails on both versions.
A test can change what the wrapper returns by binding `Promise` or
assigning the method it calls. A separate test can still distinguish
the edit. When this check rules out the last witness, report the assertion
gap and withhold a guided repair. Keep the existing boundary advice when
the numeric rule has already ruled out the expectation.

For example, changing `x === 10` to `x === 11` can change `f(11)` from
`'n'` to `'y'`. An expectation of either result distinguishes the edit.
An expectation of `'zz'` fails twice.

An operator-only edit (#22276) replaces the operator of the selected comparison
and nothing else on the line, with no other edit in the file. Where both versions
agree at the compared value (`x === 10` to `x >= 10`, `<` to `>`), the inputs that
tell them apart lie beside it, so the value is neither named nor credited. An
exact assertion on a whole owner call earns credit when both versions of the
function, run on that call's written arguments, return different values. A
function or an argument that this reading does not follow to the end (an import, a
loop, a method, a write through a cast) earns nothing. Two results that
`toEqual` calls equal (another member order, a member that holds `undefined`) are
no difference, and a function that reads a constant with an object inside another
is not followed. The named
boundary is the next integer on a side where the operators differ (`x == 11`), the
upper one first. Both versions run on every tested call with that input in the
compared parameter's place. An input on which they always agree (`if (x > 10)
return 2;` stands above) is not named. The module boundary-input fact is kept only
for one on which they always differ; when no fact is emitted,
`typescript_boundary_unconfirmed: <name>` is emitted and the repair stays open.
A compared value that is not an unsigned decimal integer, and a side that would
need a negative input, name no boundary. Where the versions disagree at the value
itself, that value stays the boundary, and an edit between `==` and `===` is not
read here.

A strictness-only edit (#20481) makes the selected equality strict or loose
(`==` to `===`, `!=` to `!==`, or back) and changes nothing else on the line.
Both versions agree at the written constant, so a test there earns no credit.
Only a value that is loosely but not strictly equal to it tells them apart, and
the adapter looks for the plain ones: `undefined` for `null` and `null` for
`undefined`; `"0"`, `""` or `false` for `0`; `"1"` or `true` for `1`; `"7"` for
`7` and `7` for `"7"`; `1` or `"1"` for `true`; `0`, `""` or `"0"` for `false`;
`0` or `false` for `""`. The first one that can decide is the named boundary
(`value == undefined`). Other spellings (`"0.0"`, `" "`, an object) also tell
some versions apart; they earn no credit here.

A call witnesses the edit when all of these are read:

- The compared parameter, or a field of an object literal passed for it, holds
  one of the inputs. An argument left out is `undefined`, a default replaces
  `undefined`, a field an object literal does not have is `undefined`, and a
  cast (`undefined as any`) is looked through.
- Nothing above the comparison writes that parameter. A write through
  parentheses, a cast or `!` (`(d as any) = 5`, `(d.kind)++`) withholds credit
  wherever it stands in the function, for that parameter and for one that a
  condition on the way or another clause of the line reads. For a field, nothing
  above it writes a field of the object or hands it on (`fill(o)`,
  `o.init()`, `const p = o`). A field another condition reads is held to the
  same rule.
- The call reaches the comparison: each `if` above it that may leave the
  function, and each `if` around it, has a test these arguments decide the
  right way. A loop, `switch`, `try` or nested function around the comparison,
  an arm of `?:` or the right side of `??` that holds it, and any other exit
  above it, is not read. A call above the line that throws
  is not seen, as for every other boundary.
- In a joined condition, every other clause permits it (#19510).

An input is dropped, neither named nor credited, when it cannot decide: the
declared primitive types rule it out (`"0"` for `n: number`), a default
replaces it, the owner writes the value first, or an `if` above the line or
another clause of the line is known to answer for it on both versions
(`!value || value == null`). `null` and
`undefined` are kept whatever the declared type, because the setting that keeps
them out (`strictNullChecks`) is not read.
A destructured parameter (`f({ d })`) is not read, so a test that passes the
input through one still reads weak.
The boundary is withheld, and the change reads weak, when no input is left, for
a `.length`, for two values that both come from the call, and when another line
of the file was also edited. A `typeof` comparison keeps the reading it has
without this rule.

The rule holds wherever the compared value goes (#22229): a condition, a
returned value (`return d == null`, `` return `${d == null ? 1 : 2}` ``) and an
assigned value or object property (`r = d == null ? 1 : 2`, also when the
comparison stands on a line of its own). A test may read the property the value is
returned in (`expect(f(undefined).kind)`) in place of the whole result, and the same
property of a local that holds the result, where the reading without this rule
credits that local; a sibling property (`f(undefined).other`) earns nothing.
The property is known for object and array literals and for a write such as
`r.kind = d == null` with a later `return r`. These earn no credit there, also when
a test passes the input:

- a read of the property when the object is returned inside a call, a spread or
  `?:` (`Object.freeze({ kind: d == null })`, `{ ...r, a: 1 }`), when a return below
  the comparison gives anything else but a plain value such as `null`, or as part
  of a larger asserted expression (`f(undefined).kind + 1`);
- an array element after a spread, a property of a returned part of the object
  (`r.a.b = d == null; return r.a;`), the outer target of a chained write
  (`q.z = r.kind = ..`), and a property of what a returned function returns;
- a function with another parameter that is destructured with a default inside;
- a declaration of a local by a comparison (`const r = d == null;`), which reads weak
  as before, and one with `let` or `var` whose comparison stands on its own line;
- a value joined with `&&` or `||`, except when the equality is itself a
  clause of the whole returned value or arrow body, on one line
  (`return e || d == null;`); a clause that wraps it (`e || (d == null ? 1 : 2)`),
  a group of clauses, a call or a template around it is not read;
- a method or getter of an object literal;
- a comparison after a `?.` in the same chain (`y?.f(d == null)`), or in the default of a destructured name;
- the default of a parameter (for an inner function, its call can replace it);
- a comparison in an inner function (`rows.filter((r) => r.v == null)`,
  `new Promise((done) => done(d == null))`) or a class field, of a local or of a destructured
  parameter;
- a value or a constant that the condition rule does not read either (`d.a.b`,
  `d[key]`, `-1`);
- a compared value under a cast, `!` or parentheses (`(d as any) == null`), and an
  equality that is itself split over two lines;
- a template inside a template, a generator, and a line on which two equalities
  changed.

A returned equality of two values and no constant (`return a == b`) keeps the
reading it has without this rule; an assigned one is withheld, as in a condition.
An equality in the argument of a call that is only made for its effect
(`log(d == null)`) keeps the reading it has without this rule.

As for every other boundary, code after the comparison is not read, also in the
same expression (a comma, an index, a later spread): when it
gives the input the same result on both versions
(`if (d === null) return 0; return d ? 1 : 0;`), the edit still reads exposed.
`crates/ripr/tests/typescript_strictness_edit.rs` checks these readings.

Two parameters compared with each other (#22428) are read by a separate rule,
since "two values that both come from the call" name no boundary above. When
the changed line is the whole returned expression `a == b` of two parameters
and the edit only makes it strict or loose (either direction, `!=` too), an
`exposed` reading needs an observed call whose two literal arguments are
loosely and not strictly equal: `null` and `undefined`, or a number, a string
and a boolean whose plain-decimal values agree (`1` and `"1"`, `0` and `""`,
`true` and `"1"`). Two values of the same kind (`f(1, 1)`, `f("x", "x")`)
answer alike on both versions, so the reading is `weakly_exposed` and the
finding names such a pair. Parentheses and a cast around a literal
(`"1" as any`, `<any>"1"`, `x satisfies T`, `x!`) are read through. A hex,
octal, `Infinity` or escaped spelling, a non-literal or missing argument and a
spread are not read and earn no credit, and no call is a witness when the
function writes either parameter (`a = String(a);`), since the comparison then
reads other values than the call passes.
`crates/ripr/tests/typescript_strictness_pair.rs` checks these readings, with
the fixtures `typescript_strictness_pair_equal_values` (weak) and
`typescript_uvu_suite_runs` (`dequal(1, "1")`, exposed; its #11137 corpus row
is the stay-exposed control).

A test can also observe a changed comparison through a mutable argument
(#18988). A synchronous, directly imported function with plain parameters
must start with the changed guard and return its first argument. All edits
in the file must be aligned replacements, with only one in this owner.
The test must have one positive `toEqual` or `toStrictEqual` check.

- At offset zero, changing `offset < 0` to `offset <= 0` can throw before
  filling a fresh `Uint8Array`. The remaining upper bound must allow the
  write. Literal writes must produce exactly the bytes the same test
  checks on that buffer with `Uint8Array.of`.
- Changing `now > state.ms` to `now >= state.ms` can select a different
  set of assignments. A literal call or a destructured row of a local
  literal table must reach equality. Only safe integer values, direct
  assignments to existing data properties and simple field increments
  are supported. The old result must match every expected field for
  every row, and the new result must differ at the boundary.

An unrelated buffer, a computed field, a spread, a table mutation or a
second edit in the owner receives no additional credit. Only the proven
assertion loses its unresolved dynamic argument limitation.
`crates/ripr/tests/typescript_argument_boundary.rs` checks both cases.

A JavaScript test can also observe the boundary through a callback argument
(#21728). The supported CommonJS module declares and exports one synchronous
function. The relative `require` must load that file. A directory request,
a bare module shadow on disk or at HEAD, or an ambiguous package
manifest earns no credit. An import without an extension in a Git checkout
requires a successful lookup of the exact name at HEAD. An empty
`.git` directory without HEAD does not establish a checkout. The lookup
still applies if a parent directory is a checkout.

The nearest package manifest sets the format of each `.js` file. Node can
inherit a format from outside the analysis root. If even one `.js` file
lacks a manifest in the snapshot along its path, the preview withholds
credit and the repair packet. The same applies when a `.js` file uses
CommonJS under a `"type":"module"` manifest. Node stops at `require` or
`module.exports` before the assertion runs. A `.cjs` file declares its
own format. Each manifest up to the analysis root must be a readable
JSON object with unique string `name` and `type` fields when present.
The check also excludes reserved bindings, possible numeric escapes and
hashbangs. A byte order mark before the hashbang can prevent startup.

Each declared `scripts.test` on the test's path
must select that file from its own package directory. A shared ancestor's
script counts. A script in a sibling source package has no bearing on
which integration test runs. A test without a package of its own has a
workspace-relative path. RIPR withholds the verification command when
the proposed working directory does not contain that test, regardless of
which runner it detected.
With no script or a plain `node --test`, Node's default file patterns
apply. Discovery skips names beginning with a dot, including directory
names. An explicit literal path can select such a file and must name the
file itself.
Node can treat a package-relative path beginning with a hyphen as an
option in the test subprocess. RIPR withholds callback credit and the
bare Node verification command. A directory argument or a quoted
reference in another file cannot establish selection. A preload
can replace the assertion before any tests run and also precludes credit.

When a capture matches but CommonJS loading or test selection cannot
be confirmed, the preview reports `static_unknown` and withholds the
repair packet. This includes a package manifest on either path that is
unreadable or a symlink. The preview leaves symlinks unresolved and
keeps the matched assertion out of the missing checks. It directs the
reader to check how the test runs. The card and assertion reference
still identify that check. A neighboring check of another input cannot
supply the verification target. The unconfirmed test earns no observer
credit.

The function's only statement changes the upper bound in
`if (n >= low && n <= high)` from `<=` to `<`. At `high` the lower bound must
allow the original branch to send `n` to a method on the first parameter.
The new branch must call that same method on the same receiver with a
different integer. Only a single line replacement and safe integer literals
qualify. The preview checks this shape for up to 16 related tests, with
each source file at most 64 KiB.

After the three plain imports, the test file may contain up to 16 top-level
`node:test` registrations. Each must be a synchronous arrow function with
an empty body, a strict equality check on equal integers or the same
capture pattern with an expectation matching the original result.

In the matching registration a fresh `let` local receives the method's sole
parameter by direct assignment. The call takes the method on an inline
object and the exact upper bound.
The next statement must be `assert.strictEqual(local, high)` from
`node:assert`. An extra write, a deferred method, a different receiver,
a mismatch in the checked value or a check before the call earns no
callback credit. A matching check reads `exposed` with no repair packet.
When equally strong tests check other inputs, the preview card, verification
command and assertion reference point to the test at the changed bound.
`crates/ripr/tests/typescript_argument_boundary.rs` checks these cases.

Three one-hop input resolutions credit the idiom shapes that reach the same
boundary without changing the guards (#4104 E):

- **Local-binding idiom**: a bare-local `observed_expression` whose single
  `const`/`let` initializer IS the owner call (`const result =
  applyDiscount(100); expect(result).toBe(90)`) witnesses through the
  initializer's arguments â€” position, arity, standalone-literal, and
  anchoring guards unchanged. For a sole direct `expect` reading the local,
  the parsed argument offset can place the read on a later line (#19354).
  The declaration must be the binding visible at
  the assertion (the same lexical scope walk as the shadow guard: a
  top-level declaration binds the whole body; a declaration inside a nested
  block binds only that block, so an outer assertion is never attributed to
  a nested helper's same-named `const`). A wrapper around the call, a
  derived value, a `let` reassigned after the call (plain or compound
  assignment, or an increment/decrement), or a twice-declared name stays
  fail-closed. This includes destructuring, loop writes and assignments
  through a type assertion. Direct `eval` can also replace a mutable
  result. A write to a different object's same-named property leaves
  the binding intact. Comments inside a call do not change the input
  that the assertion observes (#19354).
- **Grouped local calls** (#19354). Parentheses can enclose an entire
  direct call or the bare name being called, as in `const r = (pick(2))`
  or `const r = (pick)(2)`. The parser must identify the same bare
  callee and the entire argument list. A comma expression, optional
  call or expression that transforms the result gets no credit from
  this rule. The same scope, write and input checks apply.
- **Wrapped generic calls in local initializers** (#19354). An assertion
  on a single, unchanged local may establish a direct TypeScript call
  relation when the first input resolves to an integer. In
  `const r = pick<number>(2)`, the value arguments may wrap across lines.
  The name, type arguments and opening parenthesis normally share a
  line. One observed local may use an LF or CRLF break among these
  tokens when the type argument is exactly `number`. The text between
  the bare name and `(` must fit in 512 bytes and contain only
  `<number>` and ordinary whitespace. The call must have one safe
  decimal integer literal, optionally asserted as `number` below.
  The general generic call scan reads a wrapped argument list like one on
  a single line (#23023); the name, the type arguments and the opening
  parenthesis must still share a line there.
  Parentheses may group the whole generic call, as in
  `const r = (pick<number>(2))`. The bounded scan and the parser must
  agree on where the value arguments start. The parser must confirm
  that the whole initializer calls the owner. Existing import, shadow
  and boundary checks still apply.
- **Numeric input to an observed local call** (#19354). Both `pick(2 as
  number)` and `pick<number>(2 as number)` supply the same boundary
  input as `pick(2)`. The parser must confirm the whole initializer is a
  direct call with one argument. The assertion must wrap a decimal
  integer within JavaScript's safe range.
  This rule does not evaluate expressions or convert strings to numbers.
- **Operand shapes the comparison parser previously rejected**: `?.`
  normalizes to member access and `??` reads as the nullish boundary
  comparison (quote-aware, so literal contents never normalize â€” and a
  quoted `??` never arms the nullish-input path); a `yield <comparison>`
  tail classifies as a predicate and strips the keyword. For a nullish
  boundary the nullish input (`null`/`undefined`) at the left operand's read
  position is the ONLY creditable boundary input: the right-hand fallback
  literal is never creditable (a non-nullish call never evaluates it and
  behaves identically before and after), and parenthesized compound forms
  and call-shaped tails stay fail-closed.
- **Named constants**: an UPPER_CASE comparison operand resolves through a
  single immutable integer module-level `const` in the owner's own module
  (the recorded owner span first, then the owner file through the workspace
  root; a same-name declaration at any non-top-level scope is a shadow the
  changed read may observe, so resolution fails closed â€” the operand keeps
  its name and the file-level fallback never runs), and an UPPER_CASE
  argument resolves through the test body or â€” via the import record â€” a
  single such declaration in the owner's own module, mirroring the Rust
  `value_resolution::named_constant` strictness. `let`/`var`, computed
  initializers, repeated declarations, off-value constants, and constants
  imported from a module the adapter cannot resolve to the owner stay
  fail-closed.
- **Literal instance fields** (#21925). For a one-line change between
  `>` and `>=` or between `<` and `<=`, a TypeScript method can compare its
  only parameter with `this.field`. The module must export a single class
  with just that method and a field initialized to a nonnegative safe
  decimal integer.
  The method starts with the comparison and returns distinct integer
  literals on its two paths. A direct Vitest `toBe` assertion on a fresh
  `new Class().method(input)` witnesses the change when the literal input
  equals the field and the expected value matches one of the two results.
  Only plain, unaliased imports and up to 16 direct registrations in one
  test file in the root package qualify. The source scan must be complete,
  with no runner configuration, nested package or custom test command.
  For a package selected with `--root`, ripr checks ancestor runner
  configurations up to the repository boundary or the 16-level limit
  of RIPR-SPEC-0258. An unresolved boundary withholds credit. For a
  committed submodule, the superproject must pin that revision and its
  runner configuration must match the committed files.
  The tests must agree on the expected value at equality and
  check the common result at every other input. The preview card and
  oracle evidence identify the assertion at equality.
  Constructors, inheritance, getters, writes, static and `#private` fields,
  aliased receivers and setup code leave the value unconfirmed. That
  uncertainty does not establish that a test input is missing.
- **Test-side constants** (#10707, #10706): an owner-call argument that is
  a bare identifier of any spelling (`edge`, `EDGE`) resolves to its integer
  value only when the name provably has one binding, decided on the oxc
  token stream. In the test callback: exactly one
  `const NAME [: number] = <plain decimal integer>` declarator directly in
  the callback block (never a nested block, loop header, or parameter list),
  and every other occurrence in the callback a plain read after the
  declaration. At the test file's module level: exactly one top-level such
  `const`, every other occurrence in the file a plain read (the owner-module
  constant rule), and no non-file-level enclosing scope binding the name.
  The callback's own declaration decides first; a binding it refuses is
  never rescued by an outer scope. Fail-closed: `let`/`var`, a reassigned or
  updated name, a shadowing parameter, catch, function, inner declaration or
  destructuring, an object key or shorthand spelling, a second declaration,
  a computed, signed, non-decimal, fractional or non-safe-integer
  initializer, an import that does not resolve to the owner, `eval`/`with`,
  a read before the declaration, and member reads (`config.edge`, whose
  property a test can rewrite). The credit only substitutes the value for
  the name; the position, arity, off-value and expected-side rules are the
  literal path's, unchanged. Fixtures: `ts_boundary_local_constant_credit`,
  `ts_boundary_local_constant_refused`.
- **Object-row expected values** (#11196, RIPR-SPEC-0243 rule 11): a
  `row.key` expected value of a never-touched `const` object-row table, or
  of an inline `test.each` object table, is read per row as that row's
  literal only when every row holds a one-line literal at every key read;
  otherwise the dynamic-assertion refusal is unchanged. Fixtures:
  `ts_table_row_expected_credit`, `ts_table_row_expected_refused`.
- **Boundary input evidence**: for a changed predicate with a named missing
  discriminator `<param> == <operand>`, the adapter emits
  `typescript_boundary_input: parameter=<param>;index=<i>;operand=<operand>;value=<v>`
  only when, on the oxc token stream of the owner's module, `<param>` is the
  owner's plain positional parameter at index `<i>` and every later
  occurrence in the owner is a plain read (no write, update, redeclaration,
  nested parameter, catch, loop, or destructuring binding; no `arguments`,
  `eval`, `with`, or escaped identifier), and `<operand>` is a plain decimal
  integer literal or an UPPER_CASE name bound exactly once, at the module top
  level, by a non-`declare` `const` with an integer literal initializer, whose
  every other occurrence in the module is a plain read. Anything else emits
  nothing.
- **Keyword boundary evidence** (#21888): where the whole edit puts `null`,
  `undefined`, `true` or `false` in the place of one keyword, integer or plain
  string literal that `<param>` is compared with by `===` or `!==`,
  and `<param>` meets the same rules, the adapter emits
  `typescript_boundary_keyword: parameter=<param>;index=<i>;operand=<keyword>;replaced=<literal>`.
  A module whose line is not the diff's new line emits nothing.
  It says which argument the comparison reads. It does not say that a call with
  either value reaches the comparison.
- **Strictness evidence** (#20481): where the whole edit makes one equality
  strict or loose and a discriminating input is named, the adapter emits
  `typescript_boundary_strictness: inputs=<literals>`, the plain inputs it looks
  for, separated by spaces. No repair packet repeats a call for such an edit.
- **Positional comparison witnesses** (#15582): a field read such as `o.ms`
  or `this.ms` cannot use a standalone literal argument as its value, even
  when the signature binds a parameter named `ms`. Arithmetic operands have
  no simple boundary label. A simple parameter, including a Unicode binding,
  reads its own argument position. When both operands name parameters, only
  equal arguments at those two positions witness the equality boundary. An
  empty array passed to the receiver parameter witnesses a length of zero.
  For a stable receiver, a plain quoted string in that position witnesses
  its length in UTF-16 code units (#11137). So does a string built only from
  literals: `'1'.repeat(100)` with a plain integer count, a template whose
  interpolations are such strings, a `+` of them, or a name the test's own
  callback binds once with `const` to one (#20342). A name read any other
  way, another method and a tagged template leave the boundary unconfirmed.
  The string rule also abstains on parameter defaults or Unicode escapes in
  the owner.
- **Boundary parameters evidence** (#4759): when both sides of that
  discriminator are distinct plain positional parameters of the owner
  (`amount == threshold`), the adapter instead emits
  `typescript_boundary_parameters: parameter=<left>;index=<i>;operand=<right>;operand_index=<j>`
  under the same module rules, applied to each parameter: each is read-only
  in the owner, the changed line compares them as whole sides, and it runs on
  every call. No value is claimed; the call's own arguments at `<i>` and
  `<j>` decide whether it hits the boundary.
- **Boundary on a computed local** (#20482): when the discriminator's operand
  starts with a name the owner declares with `const`, `let` or `var` and
  computes itself (`word.length == 1` after a loop fills `word`), no call
  argument can equal the boundary. The class stays `weakly_exposed`; the
  missing line names the local, and the next step asks for an input that
  leads to that value and says the finding may stay after a good test. An
  edit that changes both the operator and the constant (`at !== -1` to
  `at > 0`) names the local the same way, without a boundary. A
  `const` that renames a parameter or holds a number, an owner whose
  signature cannot be read and a `typeof` test keep the boundary text. An
  owner with a rest, optional, default or destructured parameter is read from
  its signature text (#22023), so its computed local is named too and offers
  no repair packet, unless that text also spells the local's name (as a type
  property may).
  When related exact assertions spell both the arguments of their owner call
  and their expected value, the finding lists
  `typescript_boundary_local_checks: <count> at <file>:<line>, ...` (#22023)
  with the number of lines that hold one and up to three of them, closest
  test file first and its last lines first. The safe next action then speaks
  of the related tests as a whole and lists these, instead of singling out a
  test whose input or expected value ripr cannot read (a spread, a variable).
  It asks to run the related tests on both versions before adding one. A
  boundary on a parameter keeps the unreadable test, which may be the one
  that passes the boundary value.
- **Boundary on an inner function's parameter** (#23009): a comparison may read
  a parameter of a function inside the owner (`match(kind)` in a factory or a
  composable `make`). No call argument of the owner is that parameter, so the
  missing line and the next step say so in the same way as for a computed
  local, and no repair packet is offered. The class stays `weakly_exposed`. A
  function passed straight to a call (`items.filter((n) => n > 3)`) keeps the
  boundary text, since its argument may come from an argument of the owner.
- **One-line guard boundary** (#10463): `if (<a> <op> <b>) <statement>;` (also
  `else if` and `while`) reads its condition as the predicate boundary exactly
  as the braced form does, but only when the condition is one comparison of two
  simple operands. A compound (`&&`, `||`) or arithmetic condition stays
  unparsed, and a line whose condition equals the removed line's condition
  (an edit to the statement) is not a predicate boundary change.
  For a synchronous function's direct `if (condition) return [ ... ];`
  (#18984), a single replacement that keeps the guard and changes the
  length of a dense literal array reads `return_value` when a strong
  `toEqual` or `toStrictEqual` compares a whole named-import call with the
  old array as written. The call must supply literal scalar arguments and
  must not be known to skip the arm. A second literal return of the old
  length, an asynchronous modifier, a spread or a computed cell gives no
  such credit. `crates/ripr/tests/typescript_inline_array_return.rs` checks
  the braced control and the guarded form.
- **One-line guarded throw** (#20478): when a replacement line keeps an
  `else`-less `if (<condition>)` byte for byte and changes only the `throw`
  it runs (bare, or alone in a one-statement block), the line is classified as
  the braced spelling of the same owner: family `error_path`, the same oracle,
  payload, other-throw-site and guard-entry rules, and the finding names the
  `throw` statement. The `if` must be alone on its line in a function body or
  block of the owner, the diff must replace that one line of the file, and the
  guard-entry rule must be able to read the guard (it does not read non-ASCII
  owner source). An `else` on either line, a brace-less parent, a `case` list,
  template or comment text, a changed condition and a one-line
  `Promise.reject` arm keep their previous reading.
  The one-line form is stricter than the braced form. It keeps `exposed` only
  when all of these hold, and otherwise the line keeps its previous reading.
  - Both throws are `throw new X("...")` or `throw X("...")` with exactly one
    string literal and no other argument.
  - `X` on both sides is the project's own class whose message ripr can work
    out (RIPR-SPEC-0243, #23134), or one of `Error`, `TypeError`, `RangeError`,
    `SyntaxError`, `ReferenceError`, `EvalError`, `URIError`, the built-ins
    whose first argument is the message. Neither the owner's module nor the
    test file declares, imports or assigns that name anywhere, and the owner's
    module does not use `module`, `exports` or `eval`.
  - Exactly one of the decoded message and the class differs. A quote,
    semicolon, spacing, parenthesis, escape or `new`-only respelling, a
    `cause` or other argument edit, and an edit of both message and class give
    no credit.
  - The owner is a declared function, a block-bodied arrow function, or a
    method or constructor of a top-level class (#23159), not a
    generator, every parameter is a plain identifier (no
    destructuring, default, rest or `this`), and no function declaration in
    the body reuses a parameter name.
  - The `if` is a direct statement of the body. Before it there are only
    `const` / `let` declarations of plain names initialized from literals or
    plain reads of parameters and earlier such names, and `else`-less `if`
    statements that return or throw.
  - The changed condition and every earlier one hold only: parameter names;
    string, number, boolean and `null` literals; `===`, `!==`, `!`, `&&`,
    `||`, parentheses and `typeof <parameter>`; `<`, `<=`, `>`, `>=` between a
    number literal and either a parameter whose argument is a number literal or
    a `.length`; and `<parameter>.length` when its argument is a string or
    array literal.
  - One related exact error assertion calls the owner, and nothing else, with
    literal arguments that provably make the changed condition hold and take
    no earlier exit. The call is wrapped in `() => ...`, or in an `async`
    arrow for a rejection matcher. An `async` owner rejects and never throws at
    the call, so only a rejection matcher counts for it, on the call itself or
    on an arrow that returns it (`expect(load(-1)).rejects`,
    `assert.rejects(() => load(-1), ...)`), not on a block body.
  - That assertion is one the runner reaches and reads with its own matcher
    (#23033). It is a direct statement (bare, awaited or returned) of a `test`
    or `it` callback, registered at the top level or in a `describe` with no
    parameters. The registration may use `.only`, `.concurrent` or
    `.sequential`, and may take a number or an options object of literal
    values without `skip`, `skipIf`, `runIf`, `todo`, `fails` or
    `expectFailure`. The title is any value written in that place. The callback
    takes no parameter (an AVA assertion may take its context). `.each`,
    `.skip`, `.todo`, `.fails` and loops are not read.
  - Before it stand only expression statements and `const` / `let`
    declarations that the test gets past: no `if`, loop, `switch`, `try`,
    `return`, `throw`, labeled statement or block; no call of `skip`,
    `skipIf`, `runIf`, `todo`, `fail`, `unreachable`, `pending`, `plan` or
    `exit`; no `this`, computed call or computed assignment; no `await` of
    anything but an assertion; no `spyOn` of anything but `console`,
    `process`, `Math` or `Date`; no local or assignment named `expect`,
    `assert` or like a function owner (a replaced member or class is refused
    as for any member call); of an AVA context, only its assertions; no
    assertion of literals alone that fails as written; and each
    `expect.assertions(n)` names the number of `expect(..)` calls written in
    the callback. The failing literal assertions read are `assert(x)` and
    `assert.ok(x)` with a falsy `x`; `assert.equal`, `strictEqual`,
    `deepEqual` and `deepStrictEqual` with two unequal values of one kind;
    and `expect(a)` or `expect(a).not` with `toBe`, `toEqual`,
    `toStrictEqual`, `toBeTruthy`, `toBeFalsy`, `toBeNull`, `toBeUndefined`
    or `toBeDefined`. Each value is a boolean, number, string, `null` or
    `undefined` written in place; a negative number is not one, and no other
    matcher is read. A statement that merely may
    fail is accepted: where it fails on both versions the test is red on both,
    which reads here as it does for a failing value check elsewhere.
  - Anywhere in the test file, `expect` is only called, used to build a matcher
    argument (`expect.any`, `anything`, `arrayContaining`, `closeTo`,
    `objectContaining`, `stringContaining`, `stringMatching`, `expect.not.*`)
    or called as `expect.soft`, `hasAssertions`, `fail`, `unreachable` or,
    inside a test, `assertions`, so there is no `expect.extend` and no alias
    of it; there is no `eval`, `vi.mock`, `vitest.mock`, `jest.mock`,
    `doMock`, `vi.stubGlobal` or `replaceProperty`; no import renames `expect`
    or a hook; and every `beforeEach`, `beforeAll`, `afterEach`, `afterAll`,
    `aroundEach` or `aroundAll` callback is written there, takes no parameter
    and calls nothing that skips. A runner setup file is not read.
  - That same assertion passes on exactly one of the old and new errors:
    - a string payload is a substring of the message;
    - a class payload names one of the built-ins above and is read as
      `instanceof`, so it must tell the old class from the new one (`Error`,
      `Object` and any other class earn nothing);
    - a chai class and string payload needs both;
    - a `toThrow` regex is anchored plain text equal to the message;
    - a `node:assert` regex is plain text tested against `Name: message`;
    - a `toThrow` object holds `message` alone, and only where Jest runs the
      test: the file imports `expect` from `@jest/globals`, or its nearest
      `package.json` depends on `jest` or sits beside a Jest config, neither
      that manifest nor the workspace's names Vitest, no Vitest config is
      there, and the file imports no other runner. Jest compares `message`.
      Vitest 3.2 refuses a plain object as the expected value and Vitest 5
      deep-compares the thrown `Error` with it, so there the assertion fails
      on both versions (#23033);
    - a `node:assert`, AVA or `toMatchObject` expectation is a built-in
      `new X("...")` or an object with only literal `name`, `message` and
      `instanceOf` keys.

  In both spellings, a `toThrow` object earns no credit for a change that
  constructs a built-in error on both sides, or a project error class ripr
  follows to one (RIPR-SPEC-0243, #23134), when the test file imports from
  `vitest` (#23033). A project that takes Vitest's globals without an import
  keeps the braced reading.

  The one-line form starts no guided repair (RIPR-SPEC-0087). A finding read as
  the braced spelling and short of `exposed` carries
  `typescript_one_line_guard: no_guided_repair`, on which the packet projection
  refuses, and neither `typescript_error_message_pin` nor
  `typescript_error_class_pin`. A line that keeps its previous reading carries
  no such fact and gets no packet, as before.
  A method is called on an object the test builds from the class, in the check
  or before it, or on the class when it is `static`. Three things refuse it:
  the class is decorated or assigns the method itself (`this.add = ..`); the
  test hands the object to a function other than `expect`; or the object is
  built inside the checked call and that could throw too, because of a base
  class, a field or constructor that does more than store values, a setter, or
  an argument that is no literal. A changed constructor is called as
  `new C(..)`, and the fields of its class only store values.
  Object-literal methods, getters, setters, `const` function expressions and
  variable arguments are not read. A comment naming the owner does not count as a second use in
  the guard-entry rule, for either spelling.
  `crates/ripr/tests/typescript_inline_guard_throw.rs` checks these rules.
- **Unreadable changed `if` withholds** (#10776): the dead-expectation check
  folds the two branch returns of the changed `if` and withholds a boundary
  witness whose numeric expectation equals neither. When the changed line is a
  plain `if (` that opens a brace but the scan cannot read its pair (a one-line
  `if (c) { return 1; }`, which would hand it the enclosing block's returns, or
  an `if` nested in an arrow, a `function` or an object-literal or class
  method such as `pick(n) {` or `async pick(n): T {`, whose returns belong to
  that function), the check withholds as well: a pin that cannot be shown live does
  not witness the boundary, live or dead. The rule applies after the existing
  gates (an owner body, a numeric expectation, a unique changed line); where one
  of those fails, the witness decision stands as before. A changed ternary,
  `else if` head, brace-less one-line `if` (#10463) or a condition that
  continues onto the next line keeps its previous behavior. A method head is
  recognized by its signature (a name, a parameter list, an optional return
  type); a computed or string-literal name, an optional method (`pick?(n)`), an
  object-type return and a method named like a control keyword are not, and keep
  their previous behavior (#10776).

- **`typeof` kind tests** (#11196): an equality comparison of a `typeof`
  expression with a quoted type-name word (`typeof input === "function"`,
  also `!==`, `==`, `!=`, and the reversed spelling) names the missing
  discriminator `typeof <operand> == "<kind>"`. It never reads as
  `<operand> == "<kind>"`, which would name the type-name string as the input.
  Two `typeof` sides, a relational operator, or a non-literal kind name no
  discriminator. The comparison is witnessed only by an observed owner call
  whose argument at the guarded parameter's position is written as a value of
  exactly that kind (an inline function for `"function"`, a number literal for
  `"number"`, and so on; a trailing type assertion such as `as any` is read
  through). The kind's name as a string literal is a string, so
  `resolveValue("function" as any)` does not witness a `"function"` test. The
  guarded operand must be a plain owner parameter; a member read or a local
  stays unwitnessed. The repair packet's assertion shape asks for a value of
  the kind in place of the argument and never reuses the observed input, and
  the "inputs on one side of the boundary" wording is not used for this shape.
- **Negated `typeof` kind test** (#12281): when the whole edit replaces the
  guard's equality operator with its negation (`===` and `!==`, `==` and `!=`)
  and changes no other token, and the comparison is the whole condition (the
  `if`/loop test, the returned expression, or the test of a returned
  conditional, with at most `!` and parentheses around it) on a changed line
  that is itself a complete `if (...)`, `} else if (...)` or `while (...)`
  header or a `return ...;` statement (balanced parentheses and brackets, no
  trailing operator or opener), and that line is where the first statement of
  the owner's own body starts (no earlier statement can return, throw, branch
  or loop first, and the guard is not nested in a block, loop or callback),
  every input takes the other branch. A line of a condition written over
  several lines, or a guard after another statement, never qualifies. An observed
  owner call whose argument at the guarded parameter's position is written as
  a value of any readable kind then witnesses the change, so
  `expect(resolveValue(42)).toBe(42)` against a flipped
  `typeof input === "function"` reads `exposed` and offers no repair start. An
  edit that changes the kind name, also changes another token, swaps `===`
  for `==`, or negates a clause joined by `&&` / `||` or nested in another
  conditional (`typeof input !== "function" && flag`) keeps the exact-kind
  rule above, and an argument whose kind the text
  does not fix (an identifier with no resolved constant, a call) still
  witnesses nothing.
- **Faithful boundary discriminator** (#11256): a predicate's missing
  discriminator reads its comparison in code spans only, and a quoted operand
  is one operand whatever it holds. `arg !== "--"` and `mode === "a b"` are not
  cut at the `-` or the space (`arg == "`); holding characters the
  discriminator vocabulary does not carry, they name no discriminator and the
  finding offers no repair start. A comparison operator inside a string literal
  is no comparison. `if (arg === "stop")` still names `arg == "stop"`. Which
  comparison of a compound condition changed is chosen from the old and new
  line (#10399).
- **Derived boundary operand** (#11256): when the compared side is a local the
  owner binds only from a call (`const type = getType(key);`) whose arguments
  name no owner parameter, and the other side is a literal, no test call can
  set the value. The finding lists
  `typescript_boundary_operand_derived_unresolved` and offers no repair start,
  because the existing tests may already notice the change through the result.
  A parameter operand, a call over a parameter (`kindOf(name)`), a non-call
  initializer and an owner without a fixed positional signature keep their
  previous reading.
- **Open gap reason in the after phase** (#11196): when `agent verify` refuses
  a gap that still reads open, the refusal appends the missing discriminator
  the before and after check-findings artifacts already state (unchanged, or
  changed from one to the other). With no discriminator in the after artifact
  it appends nothing; the refusal reads as before and no reason is invented.
- **Strictness flip whose branch returns a compared operand** (#17779): when
  the only change flips `<` and `<=` (or `>` and `>=`) in a single-line guard
  `if (left op right) return x;` (or `return left op right ? x : y;`) and `x`
  is `left` or `right`, the changed input `left == right` reaches a branch
  whose result equals both operands there. Whether the code after the guard
  returns something else at that input is not modelled, so the finding names
  no missing discriminator, emits no repair packet, and its next step asks the
  reader to check that by hand. A branch that returns any other expression,
  including one over a compared operand (`lo - 1`), keeps the boundary
  discriminator. Fixtures: `javascript_boundary_flip_returns_compared_operand`
  and the control `javascript_boundary_flip_returns_other_value`.

When the adapter cannot classify, it emits one of the `static_limit_kind`
values defined in RIPR-SPEC-0026:

- `dynamic_dispatch` (e.g., computed member calls such as `obj[methodName]` followed by invocation)
- `metaprogramming` (e.g., decorators applied at the syntax site)
- `missing_import_graph` (the symbol is imported from a module the
  adapter cannot resolve syntactically)
- `mocked_module` (e.g., `vi.mock(...)` / `jest.mock(...)` indirection
  observed)
- `unsupported_syntax` (e.g., TypeScript syntax the parser flags as
  unsupported for this preview)

For a single-line replacement inside an inline React hook argument, the
import check excludes just the wrapper callee on that line (#21733).
The adapter must identify a unique React binding and locate the edit in the
callback body (`useCallback`, `useMemo`, lazy `useState`, reducer or initializer
of `useReducer`) or initial value (`useState`, `useRef`, `useReducer`).
Nested functions, dependency arrays and ambiguous bindings retain the ordinary
analysis. Other imported calls on the line still count. The next step names
the returned function, render or dispatch to exercise. An otherwise ambiguous
edit to a call argument in a concise `useCallback` body displays as a side
effect. An otherwise exposed edit in a supported block-bodied hook callback
stays weak without a repair target. A render alone does not establish
invocation of a returned function or reducer, and an assertion on unrelated
state does not show that it observes a memo calculation or initializer.
This gives no assertion credit for a React state update.

### Strong check that is not tied to the changed line

When a related test carries a strong exact-value or snapshot check, the
classifier reached the generic fallthrough, and no missing discriminator,
static limit or named limitation applies, the finding's next step says the
check is already strong but cannot be tied to the changed line and asks for an
input that flips the changed branch (#12463). The text lives in one shared
constant that the classifier writes and the preview card reads; the card
wording applies only to a non-exposed finding carrying exactly that next step
with a strong snapshot or exact-value oracle. It never asks for another
exact-value assertion and never produces a repair packet.

The decision is excluded, and keeps the generic "add a test that exercises the
changed behavior" step, when no input can flip the change: an unwitnessed
update of a field (`this.hits += 1`) whose new value reads none of the owner's
parameters, as when the test overwrites the field before reading it, reads an
accessor-backed field, or runs a table whose rows never call the method
(`ts_field_update_overwrite_*`, `ts_field_update_table_zero_rows`,
`ts_field_update_getter_backed`). A deleted call is also excluded, counted or
not, because it has no branch for an input to flip; the
`typescript_call_removal_*` fixtures keep their previous wording. The positive fixtures are
`ts_strong_snapshot_untied` (literal inline snapshot) and
`ts_coincident_state_update`.

## Required Evidence

The TypeScript preview contract is supported only when the implementation
can show:

- a fixture corpus pinning at least one example per owner kind above
- a fixture corpus pinning at least one example per oracle kind above
- a fixture corpus pinning at least one example per probe kind above
- a fixture corpus pinning at least one example per `static_limit_kind`
- fixtures cover `*.ts`, `*.tsx`, `*.js`, and `*.jsx`; the modern ESM/CJS
  suffixes (`.mts`, `.cts`, `.mjs`, `.cjs`) are covered by adapter routing and
  module-identity tests, plus end-to-end `analyze_diff` discovery and
  oracle-credit tests for `.mts` and `.cts` only â€” not by golden fixtures
- a fixture proving `async` `test`/`it` resolves and rejects classify
  correctly
- a fixture proving snapshots are tagged medium and static-limited and
  never yield `exposed` by themselves
- generated CI fixtures cover TypeScript preview output visible only
  when `[languages]` declares `typescript`
- LSP protocol smoke covers a TypeScript seam diagnostic, hover, code
  action, and evidence packet
- VS Code e2e smoke covers opening a TypeScript file when the adapter is
  enabled
- `cargo xtask dogfood` records a checked TypeScript preview receipt
- the preview repair-loop corpus can opt into semantic assertions that require
  an operator verify command and receipt command while also requiring the source
  fixture to withhold packet-ready verify evidence (`typescript_verify_command`
  and preview-card `verify.command`) until a complete repair-packet contract
  exists
- the capability matrix gains `TypeScript preview static facts` at
  `alpha`, marked preview, with metrics from RIPR-SPEC-0026 plus
  TypeScript-specific counts where the language adds vocabulary

## Non-Goals

- No type checking, type narrowing, type inference, or `tsc` dependency.
- No `package.json` parsing or dependency-graph resolution.
- No source map consumption.
- No bundler integration (webpack, esbuild, vite, rollup, parcel).
- No Node test runner integration (mocha, jest, vitest) beyond syntax
  pattern recognition.
- No JSX semantic analysis beyond detecting the syntactic component
  shape.
- No mocking framework introspection beyond syntactic recognition.
- No automatic source edits, generated tests, or provider calls.
- No claims of parity with Rust evidence.

## Acceptance Examples

1. Function with boundary gap:

   ```ts
   export function applyDiscount(amount: number, threshold: number) {
     if (amount >= threshold) {
       return amount * 0.9;
     }
     return amount;
   }
   ```

   Existing tests:

   ```ts
   test('discount applies above threshold', () => {
     expect(applyDiscount(100, 50)).toBe(90);
   });

   test('no discount below threshold', () => {
     expect(applyDiscount(10, 50)).toBe(10);
   });
   ```

   Expected static evidence:

   - owner: `applyDiscount` (`function`)
   - predicate probe: `amount >= threshold`
   - oracle: `exact-value` via `.toBe(90)` and `.toBe(10)`
   - missing discriminator: `amount === threshold`
   - finding emits `language = "typescript"`,
     `language_status = "preview"`, `owner_kind = "function"`

2. Snapshot oracle:

   ```ts
   test('renders header', () => {
     expect(render(<Header user="ada"/>)).toMatchSnapshot();
   });
   ```

   Expected static evidence:

   - oracle: `snapshot` (medium)
   - finding stays `weakly_exposed` and names
     `typescript_snapshot_discriminator_unresolved`

3. Dynamic dispatch limit:

   ```ts
   function dispatch(actions: Record<string, () => void>, key: string) {
     actions[key]();
   }
   ```

   Expected static evidence:

   - probe emits `static_limit_kind = "dynamic_dispatch"`; finding stays
     conservative.

4. Untested sibling owner in a tested module:

   ```ts
   // src/pricing.ts
   export function discountedTotal(amount: number) { /* tested */ }
   export function loyaltyPrice(amount: number, years: number) {
     if (years >= 5) {
       return amount - Math.floor(amount / 20);
     }
     return amount;
   }

   // test/pricing.test.ts â€” never references loyaltyPrice
   import { discountedTotal } from "../src/pricing";
   it("no discount below threshold", () => {
     expect(discountedTotal(5000)).toBe(5000);
   });
   ```

   Expected static evidence:

   - changed `loyaltyPrice` lines classify `no_static_path` with
     `reach no: 0 related test(s) found for owner \`loyaltyPrice\``;
   - no related test is listed, and the missing line names the absent
     reference (`No test references \`loyaltyPrice(\``);
   - the same file still relates both tests to `discountedTotal`, which they call.

## Test Mapping

Follow-up fixtures and tests cover the owner, test, assertion, related
test, probe, and static-limit cases listed under Required Evidence, plus
generated CI behavior and LSP smoke coverage. The Bun Blob / `ArrayBuffer`
preview calibration corpus is also summarized by
`xtask/src/main.rs::tests::bun_ub_calibration_report_summarizes_calibrated_states`
and
`xtask/src/main.rs::tests::bun_ub_calibration_command_writes_markdown_and_json`,
which keep TS-discriminated, missing-discriminator, mention-only, and
bridge-unknown cases advisory and non-repair-ready.

`crates/ripr/src/analysis/language/typescript/tests/renamed_default_runner_tests.rs`
pins #16431: a tape default bound as `check` by `require()`, import-equals or
an ES default import, and renamed ava and `node:test` default imports read
`exposed` like the `test` reference, while a written binding, mocha's and
node-tap's defaults, a local module's default and a `.skip` call stay
`no_static_path`.
`a_default_runner_named_like_a_suite_registers_its_tests` pins #16436: a
tape default bound as `suite` or `describe` and a `node:test` default bound as
`suite` read `exposed`, as do `suite.only`, a call inside a `describe`, and a
genuine Vitest `suite` import. Mocha's default, `suite.skip`, a suite-level
local `suite` and `import { test as describe }` stay `no_static_path`.
`awaited_default_runner_named_like_a_suite_is_indexed_without_a_gap`
pins the awaited form: indexed, with no partial-extraction disclosure.

## Implementation Mapping

The first implementation landed under Campaign 27 work item
`analysis/typescript-preview-adapter`. Follow-up completion work belongs to the
TypeScript preview completion lane and should use
`plans/typescript-preview-completion/implementation-plan.md` as the PR queue. No
follow-up may change Rust behavior, preview advisory status, default gates,
badges, baselines, RIPR Zero eligibility, provider behavior, generated tests,
source-edit behavior, or runtime mutation execution unless a later accepted
contract explicitly changes that boundary. `cargo xtask bun-ub-calibration`
is an xtask-only operator report over the existing Bun calibration corpus; it
does not promote TypeScript/JavaScript preview evidence or run TypeScript,
JavaScript, Bun, mutation, provider, generated-test, or source-edit workflows.

## Later Amendment

RIPR-SPEC-0243 (2026-10-04) states the whole TypeScript oracle, reach and
verdict chain. It corrects the snapshot strength in place above: the code
reads `snapshot` / medium, not weak, matching the Rust chain. A snapshot
still never yields `exposed` by itself, because only a strong oracle does.

## Metrics

In addition to the cross-language metrics in RIPR-SPEC-0026, the
TypeScript adapter contributes:

- `language_adapter_typescript_findings_preview`
- `language_adapter_typescript_owner_function`
- `language_adapter_typescript_owner_method`
- `language_adapter_typescript_owner_class_method`
- `language_adapter_typescript_owner_arrow_function`
- `language_adapter_typescript_owner_component`
- `language_adapter_typescript_oracle_exact_value`
- `language_adapter_typescript_oracle_error_path`
- `language_adapter_typescript_oracle_side_effect`
- `language_adapter_typescript_oracle_snapshot_weak`
- `language_adapter_typescript_oracle_smoke`
- `language_adapter_typescript_related_imported_owner_call`
- `language_adapter_typescript_related_method_receiver_call`
- `language_adapter_typescript_probe_predicate`
- `language_adapter_typescript_probe_return_value`
- `language_adapter_typescript_probe_error_path`
- `language_adapter_typescript_probe_field_construction`
- `language_adapter_typescript_probe_call_side_effect`
- `language_adapter_typescript_probe_mock_interaction`
- `language_adapter_typescript_probe_ambiguous_suppressed`
- `language_adapter_typescript_static_limit_mocked_module`
- `language_adapter_typescript_bun_ub_array_buffer_facts`
- `language_adapter_typescript_bun_ub_stable_byte_oracle_facts`
- `language_adapter_typescript_bun_ub_bridge_hints`
- `language_adapter_typescript_bun_ub_cross_language_grip_states`
