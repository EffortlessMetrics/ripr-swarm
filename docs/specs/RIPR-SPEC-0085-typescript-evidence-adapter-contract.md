# RIPR-SPEC-0085: TypeScript Evidence Adapter Contract

Status: proposed

Owner: product / swarm

Created: 2026-06-12

Linked proposal:

- None yet

Linked ADRs:

- ADR 0008 — Rust-native `oxc` parser adoption for the TypeScript adapter

Linked plan:

- `docs/IMPLEMENTATION_CAMPAIGNS.md` — TypeScript evidence-adapter wave

Linked issues:

- #1150 — decompose the TypeScript adapter monolith (PR 0, prerequisite)
- #1146 — unify the per-surface fail-closed evidence-state vocabulary

Linked PRs:

- #1151 — behavior-preserving decomposition of `typescript.rs` into `analysis/language/typescript/` (the structural foundation this contract extends)

Support-tier impact:

- **No tier change. TypeScript stays `preview`.** This spec defines the
  contract by which the *existing* `oxc`-AST preview adapter becomes a
  reliable, bounded evidence adapter. It promotes nothing on its own.
  Promotion to a higher support tier requires dogfood evidence plus a
  TypeScript route-quality slice, and remains governed by the canonical
  ledger in [support tiers](../status/SUPPORT_TIERS.md).
- The contract is fail-closed by construction: an analysis either produces
  a *complete* bounded repair packet or a *named* limitation. Nothing in
  between is emitted as actionable.

Policy impact:

- Register this spec in `policy/doc-artifacts.toml`, the spec index
  (`docs/specs/README.md`), and `.ripr/traceability.toml`.
- No new crates, binaries, dependencies, parsers, runtime executors, or
  LSP servers introduced by this spec. The parser (`oxc`) is already
  adopted (ADR 0008).

## Problem

RIPR already ships a TypeScript adapter. It is **not** greenfield and it is
**not** a regex pile: it is built on the `oxc` AST (`oxc_parser` / `oxc_ast`
/ `oxc_span` / `oxc_ast_visit`, gated behind the `lang-typescript` feature, blessed by ADR
0008), and it already performs *preview-grade* test discovery, oracle
extraction (`toBe` / `toEqual` / `toThrow` / `rejects.toThrow`), owner and
related-test inference, a Bun cross-language bridge, static limits, and
actionability classification. A complete native packet can carry
`repair_packet_ready: true` while its authority remains
`preview_advisory_only`. Incomplete evidence requires a named limitation.
RIPR-SPEC-0087 and RIPR-SPEC-0088 govern validation and projection. The
configured Bun cross-language route has its own advisory limits under
RIPR-SPEC-0071.

This umbrella contract defines the shared acceptance criteria for runner
inference, package ownership, limitations and packet readiness.
It complements, and does not duplicate:

- [RIPR-SPEC-0027](RIPR-SPEC-0027-typescript-preview-static-facts.md) — the
  TypeScript-family static fact vocabulary (owner / test / assertion /
  probe facts).
- [RIPR-SPEC-0071](RIPR-SPEC-0071-typescript-bun-evidence-use-case.md) — the
  TypeScript/Bun cross-language evidence use case.
- [RIPR-SPEC-0062](RIPR-SPEC-0062-cross-language-oracle-graph.md) /
  [RIPR-SPEC-0063](RIPR-SPEC-0063-cross-language-evidence-router-ux.md) —
  the cross-language oracle graph and its surfacing.

## Behavior

### The two-outcome contract

For each changed TypeScript/JavaScript surface a diff reaches, the adapter
resolves to exactly one of:

1. **A bounded TypeScript repair packet** — emitted only when the full
   field contract below is satisfied. Safe for a human or coding agent to
   act on.
2. **A named TypeScript limitation** — emitted whenever any required field
   is unresolved. It routes the gap into analyzer backlog instead of
   silently dropping it or pretending it is actionable.

The trust rule is invariant across the wave:

```text
actionable  = the full repair-packet contract is satisfied
everything else = a named limitation, never a partial/implied packet
```

### Capped workspace read disclosure

Every source refused by the per-file or aggregate byte cap contributes to
read-limit disclosure, including refusals after the first aggregate-budget
failure. Files that still fit the remaining budget remain eligible. Ordinary
IO failures retain their separate channel.

The existing shared disclosure samples the first eight refused paths, changed
files first and then in sorted order. More than eight refusals add one summary with the true total in
`affected_items`; twelve refusals therefore produce eight paths and one
summary with `affected_items: 12`. The limited outcome remains explicit and
recovery names the configured read caps. This bounds emitted entries without
changing read admission, cap defaults, or TypeScript's support tier (#7868).

### Diff with no analyzable file

A diff whose changed files include no TypeScript or JavaScript file the adapter
would analyze (accepted extension, not generated, not under an excluded
directory unless declared hand-written) and no Rust file a Bun bridge profile
reads against the TypeScript tests does not index the workspace. The adapter
returns the empty complete result: no findings, no changed-file count and none
of the workspace-wide limitations above (read caps, discovery cap, skipped
links), because those describe files the diff never consulted. Any diff that
does include such a file reads the workspace as before (#10931).

### Reality baseline (what already exists)

```text
parser:            oxc AST (ADR 0008), feature `lang-typescript`
discovery:         naming-pattern test-file detection (preview)
oracle extraction: expect toBe/toEqual/toStrictEqual/toThrow, rejects.toThrow (preview)
ownership:         owner + related-test inference (preview)
cross-language:    Bun bridge states (preview)
limits:            generic StaticLimitKind buckets
actionability:     preview_advisory_only, with readiness subject to packet validation
```

### Repair-packet field contract

A TypeScript repair packet is emitted **only when every field below is
present and evidence-backed**. A missing field is not a weaker packet — it
is a limitation.

```text
canonical_gap_id
language = "typescript"
gap_state = actionable
repair_kind
target                         # the test/observer file to edit
target_test_or_observer_shape  # e.g. expect(...).toThrow(...)
verify_command                 # evidence-backed; never invented (see runner rules)
receipt_command
allowed_edit_surface           # the edit cage
must_not_change                # e.g. native binding, public API
confidence
raw_evidence_refs              # file:line back to the AST evidence
```

Hard rules (no exceptions):

```text
no verify_command  -> no packet (limitation)
no target          -> no packet (limitation)
no edit cage       -> no packet (limitation)
no actionable state-> no packet (limitation)
never invent a verify_command from a file extension alone
never invent a target file
never suggest a Rust test for a TypeScript gap
```

### Supported runner inference

A `verify_command` is emitted only when repo evidence supports it
(package manifests, lockfiles, declared scripts, workspace layout):

```bash
bun test <file>
<launch> vitest run <file>
<launch> vp test run <file>
<launch> jest --coverage=false <file>
<launch> ava <file>
<launch> mocha <file>
node --test <file>
npm test -- <file>
pnpm test -- <file>
yarn test <file>
```

For JavaScript suites under a dispatcher or a chained script, a registration
through `node:test` supports `node --test <file>`. A finding uses the related
test's registration. Workspace readiness counts the file once when it finds
a registered test with the same runner evidence. A quoted pattern such as
`'a|b'` remains an argument to a single runner; an unquoted pipeline or
command separator prevents the package-script file fallback (#17146).

For a pnpm workspace whose root runs Vitest, a member's own test is run from the
root as `pnpm exec vitest run <path from the root>` (#17529). All of this must
hold:

- `pnpm-workspace.yaml` lists the member in a block list of `packages`
  patterns, and no `!` pattern excludes it;
- the root installs Vitest, directly or through a catalog, its `test` script is
  Vitest alone, and it has no `pretest`, no `jest` entry and no other package
  manager. No root script runs Vitest with `--config`, `--root` or `--dir`;
- the root has at most one `vitest.config.*` (or, without one, one
  `vite.config.*`), and no `vitest.workspace` or `vitest.projects` file;
- the member names no test runner in its dependencies or scripts, and has no
  lockfile. It has no Jest config, and a Vitest or Vite config of its own only
  when the root config names `projects`;
- the test file imports `vitest`, or loads no runner module while the root
  config or the member's own sets `globals: true`.

The command names one file, so a run whose config leaves it out finds no test
files and exits 1. A root config ripr cannot read (`projects`, a spread, a
shared base) therefore keeps the command. A config that is read and leaves the
file out, or any that mentions `passWithNoTests`, withholds it. Focused and
self-skipping tests are read as in a single package. The npm rule below is
narrower.

For a private npm workspace with a package lock, an explicit member can use
the root Vitest runner for its own changes (#17529). The root must declare
Vitest and run `vitest` or `vitest run` directly, with no `pretest`, `posttest`
or `jest` entry. The command is withheld in each of these cases:

- The member depends on `jest`, `@types/jest`, `ts-jest`, `babel-jest`,
  `vitest`, `mocha`, `@types/mocha` or `ava`, has a lockfile, `packageManager`
  or `jest` entry, a `test` or `test:*` script, or any script that names a test
  runner or `--test`. Typings such as `@types/node` are not a runner.
- Another root script runs tests in a custom way: it names a runner other than
  plain Vitest, or runs Vitest with anything besides `run`, `watch`, `--run`,
  `--watch`, `--coverage`, `--ui` or `--reporter <name>`.
- Another root script re-invokes a `test` or `test:*` script through `npm`,
  `pnpm` or `yarn` with anything after the script name. Without arguments, the
  target script is judged on its own.
- A Vitest, Vite or Jest config file, `vitest.workspace` or `vitest.projects`
  sits at the root, in the member, or in a directory above the root up to the
  repository top.
- The test file may hold a focused test or suite: an `only` member or option,
  or an option value that cannot be read. Vitest then skips the related test.
- The related test, or a `beforeEach` or `aroundEach` hook in its file, may skip
  the test: its callback is not written in place or takes more than `expect`
  from the test context. The options `skip`, `todo` and `fails` on the related
  test count too, unless they are `false`.

A runner is a whole script word, such as `jest` or `node_modules/.bin/jest`,
or a word ending in `-runner`; a file name such as `tsconfig.vitest.json` is
not one. A `-c` or `--config` flag on another tool does not count.
The rule accepts literal members and single-level trailing `/*` patterns.
The related test must be a call to an imported Vitest `it` or `test` at top
level, outside `describe`, in a `.test` or `.spec` JavaScript or TypeScript
file that is not under a `cypress` or `dist` directory. A name that Vitest
excludes by default, such as `vite.config.test.js`, gets no command. The
command uses the root as its working directory. A test in a sibling package
keeps its existing route. Known limit: a script that runs tests through a
wrapper file (`node scripts/unit.js`) is not recognized as a test run. Nor are
other wrapper CLIs, such as `nx test` or `turbo test`, or runner packages
outside the lists above.

Jest runs with `--coverage=false` (#17346): a single-file run cannot meet a
global `coverageThreshold`, so with `collectCoverage: true` it exits 1 after
every test passes. Jest also reads a positional argument as a regular
expression, so a path holding any of `()[]{}+*?^$|`, such as
`pages/[id]/x.test.ts`, is named with
`<launch> jest --coverage=false --runTestsByPath <file>` (#20657). Those are the
only runner options a producer emits, and the command validators accept them
only directly after `jest`, in that order.

A framework binary installed as a devDependency lives in
`node_modules/.bin`, which is not on `PATH`, so `<launch>` is the resolved
package runner's local-binary launcher: `npx --no-install` (npm, or no
resolved runner), `pnpm exec` (pnpm), `yarn` (Yarn), or `bun run` (Bun). A bare
`vitest run <file>` fails with "command not found" when pasted into a shell at
the package root. Each launcher runs only the installed binary: `npx` without
`--no-install` and `bunx` fetch a missing package from the registry (npx skips
its prompt in a non-interactive shell), which would run an unlocked version.

One more option comes from the package itself (#17346). When `scripts.test` is
one plain `jest` or `vitest` command that names a config (`--config <path>`,
`--config=<path>` or `-c <path>`), the command passes the same config directly
after the runner: `<launch> jest --config <path> --coverage=false <file>` or
`<launch> vitest run --config <path> <file>`. The path must stay inside the
package and hold only ASCII letters, digits, spaces and `.` `_` `/` `-` `@`
`+`. A script that names any other path gets no `verify_command`, because the
command without the flag would load a different config. The command validators
apply the same path test and accept the flag once, in that place only.

The runner may stand in another script than `scripts.test` (#22857). A `test`
that only calls scripts of the same manifest without arguments, joined by `&&`,
takes the framework and the config from the first of them that starts Vitest or
Jest. A manifest without a `test` script takes the framework from a `test:*`,
`test-*` or `unit` script that is one plain `vitest` or `jest` command without
a config, unless such scripts name both runners. A script with a watch flag, a
filter, an environment variable or an unknown option names no runner this way.
This also holds for a package that lists only `@types/node`.
A test file that names `node:test` keeps `node --test <file>`.
When `test` calls several Vitest scripts, the command takes the config of the
first one that is read and runs the related test, by its `include` and
`exclude`; else that of the first one that is not read exactly. When every
config is read and leaves the test out, no command is named (#22942).

`npm test -- <file>`, `pnpm test -- <file>` and `yarn test <file>` run the
manifest's `scripts.test`, so they are never emitted when that script is the
`npm init` placeholder (`echo "Error: no test specified" && exit 1`).

Choose the verification route from package runner evidence. An import in a
related test cannot establish that the entire file runs directly under Node.
File startup still evaluates skipped registration calls, which may rely on a
package script to supply their runner. Retain the package route when test
extraction is the only evidence for a direct Node command.

An unresolved or ambiguous runner becomes the named limitation
`typescript_test_runner_unresolved`. No command is ever synthesized from
the file extension alone.

### Supported oracle shapes (v1)

```text
expect(value).toBe(...)            -> exact_value
expect(value).toEqual(...)         -> exact_value
expect(value).toStrictEqual(...)   -> exact_value
expect(fn).toThrow(...)            -> error_variant
await expect(p).rejects.toThrow(...) -> promise_rejection
assert.equal / strictEqual / deepStrictEqual -> exact_value
t.equal / t.deepEqual              -> exact_value
```

#### Execution-context (`t.*`) assertion shapes

The bounded node-tap profile (#9187) admits the named `test` export from
`require('tap').test`, destructured `{ test }`, and named ESM imports. A
default or namespace ESM import also registers through a direct `.test(...)`
call while the runner object is used only for those calls. The bounded
reader withholds registration when the object is passed elsewhere, its
method is replaced or its name is shadowed. Multiple registrations also need
callbacks with bounded uses of their contexts. A subtest can use its parent
to replace the runner before a later call. Another Tap import can expose
the same runner. Jest-style registration chains are outside this profile.
An inline callback may use two-argument `equal` / `strictEqual`, two-argument
`same`, and `throws` with one inline synchronous arrow or non-generator
function. Tap's `same` compares recursively with coercion and supplies weak
relational evidence. Bare `throws` checks only that an error occurred and
supplies weak broad-error evidence. Its context is used solely for those calls
and completion: a synchronous callback needs one final `t.end()`, while an
async callback can return its lifetime without `end`. Rebinding, matcher
replacement, context escape, opaque code, early completion, skipped assertion
options and other methods withhold oracle credit. Existing registration
skip/todo and detached-callback fences still apply. This profile does not
establish general tap coverage, runtime adequacy, or a support-tier change.
Tap callbacks without a modeled oracle keep unresolved assertion admission;
the profile does not establish absence of runner plan/completion checks.
Tap registration arguments with ambiguous option or callback roles withhold
oracle credit. A uniquely bound, preceding top-level `const` string literal
remains a supported computed name; literal options must be simple data and
may not supply a prototype.
Tap does not establish an ambient Jest `expect`; assertion-library imports
retain their independently verified bindings.

AVA, tape, and `node:test` do not use the global `expect(...)`; they assert
on the execution context passed as the test callback's first parameter
(conventionally `t`):

```text
test('name', t => { t.is(actual, expected) })
```

These are recognized **only** when the member object identifier matches the
callback's first parameter name (extracted from the `test(...)` / `it(...)`
callback). This receiver gate is the fail-closed guard: an unrelated
`helper.is(a, b)` or `validator.equal(x, y)` is **not** an assertion, because
its receiver is not the test parameter. The argument order is
`(actual, expected[, message])`, so `observed_expression` = arg 0 and
`expected_value_or_variant` = arg 1 when it is a concrete literal.

```text
t.is                                -> exact_value (strong)      # AVA
t.not                               -> relational_check (weak)   # AVA
t.equal / t.strictEqual             -> exact_value (strong)      # tape / node:test
t.notEqual / t.notStrictEqual       -> relational_check (weak)   # tape / node:test
t.deepEqual                         -> exact_value (strong)      # shared
t.notDeepEqual                      -> relational_check (weak)   # shared
t.true / t.false                    -> exact_value (strong) for AVA's own test import, else smoke_only (smoke)  # RIPR-SPEC-0243, other assertion tables
t.truthy / t.falsy / t.pass / t.fail / t.assert / t.ok / t.notOk -> smoke_only (smoke)
t.throws / t.throwsAsync / t.notThrows / t.notThrowsAsync -> broad_error (weak)  # except RIPR-SPEC-0243 rule 10 (AVA message object, optionally with instanceOf)
t.regex / t.notRegex / t.like / t.notLike -> relational_check (weak)
<any other t.method>                -> not an oracle (fail-closed)
```

The v1 TypeScript adapter does not emit a separate `deep_value` oracle kind:
positive deep equality forms are represented as `exact_value` / strong when the
matcher is recognized and receiver-gated. Negated deep equality is relational /
weak because it proves non-equality rather than the exact changed value.

An unrecognized `t.method(...)` is **not** credited as an oracle (it yields
no assertion at all), so a method ripr does not understand can never inflate
a finding to `exposed`. A callback that takes no receiver parameter (the
Jest/Vitest convention) never attempts `t.*` matching.

Each extracted oracle carries `file:line`, `oracle_kind`,
`observed_expression`, `expected_value_or_variant`, `confidence`, and a
`raw_evidence_ref`. A raw textual mention is never an oracle.

### TypeScript limitation taxonomy

Unresolved evidence routes to a *named* TypeScript limitation, each with a
sample source and a `repair_route` (analyzer backlog pointer):

```text
typescript_test_runner_unresolved
typescript_oracle_helper_gated
typescript_custom_matcher_unresolved
typescript_snapshot_discriminator_unresolved
typescript_table_case_unresolved
typescript_mock_only_observer
typescript_dynamic_assertion_unresolved
typescript_target_unresolved
typescript_import_graph_unresolved
```

`typescript_table_case_unresolved` is emitted only from a real table-case
producer: an oracle-eligible `test.each(...)` / `it.each(...)` test whose
matcher expected value is row-derived or otherwise dynamic and whose rows the
adapter cannot bind. Same-file inline literal rows are read one concrete case
per row (RIPR-SPEC-0243) and do not emit it. The finding may still carry useful
preview evidence; the limitation stays advisory and emits no repair packet by
itself.

#### An unread check is not a gap

A related test can check the changed value with a call the adapter does not
read: a matcher outside the recognized set (`toHaveTextContent`,
`toBeInTheDocument`, a custom matcher), or a truthiness or size check on a
Testing Library query (`expect(getByText("Paid")).toBeTruthy()`), where the
query itself fails when the page does not show the text (#17571). Only the
library's own lookups count (`Role`, `LabelText`, `PlaceholderText`, `Text`,
`DisplayValue`, `AltText`, `Title`, `TestId`): `getById` and the changed
function itself are no page query. For a
component whose related tests read nothing it returns, a call check on a
callback the test passes in (`expect(onPick).toHaveBeenCalledWith(4)`) counts
too. When the best
related oracle is `unknown`, `smoke_only` or `relational_check` and a related
test holds such a check, the finding reads `static_unknown`, not
`weakly_exposed`. Its missing line names the test, its line, and the matcher or
query, and its next step asks for a check by hand, not for a new assertion.

The check counts only when it may see the changed function: the observed
expression or the matcher's argument reads its call, a local bound from it, or
a value the test handed to it. A page query counts when the test rendered the
component before it; a mock counts when the test passed it in or the component
names it. A check of another function, of a literal, or of a project's own
object with a `getByText` method keeps the finding as it is, and so does a
check that runs before the function is first used. A name that neither the
test file nor an import binds counts, since ripr cannot tell what it holds.

A query for a literal text or accessible name that the changed line of a
component spells, before or after the edit (`getByText("9+")` when `"9+"`
becomes `"10+"`), is not an unread check: it can be compared with the edit, so
the finding keeps its reading.

The gap stands when no related call passes the boundary input of a changed
comparison, or when no test input enters the changed branch: those readings do
not depend on the matcher. This rule never adds credit.

### Source-to-test ownership and the cross-language boundary

Ownership prefers same-package, direct-import, nearby-naming, runner-path
evidence; unknown ownership fails closed into `typescript_target_unresolved`.

Cross-language Rust/native coverage rides on this adapter as one use case,
not the whole feature:

```text
Rust/native seam -> binding/export -> TS/JS callsite -> TS/JS oracle -> external evidence
```

Cross-language states stay honest: `typescript_oracle_established`,
`typescript_oracle_missing_discriminator`, `typescript_mention_not_observer`,
`bridge_unknown`, `cross_language_oracle_visibility_unresolved`. A mention is
not an observation; `bridge_unknown` is a *feature* (a named limitation),
not a guess.

### Package workspace markers

Structural-marker hardening (#8126) narrows the former field-presence rule for
package-discovery evidence: a top-level `package.json` `workspaces` field marks
a workspace only when its value is an array or object, including Yarn object
forms. Scalars (string, number, Boolean, or `null`) do not mark a workspace.
The same predicate governs implicit CLI roots (RIPR-SPEC-0009). The existing
pnpm marker, selected-root traversal boundary, nearest package root, and
package-root fallback remain unchanged. This is structural recognition without
member/glob/schema validation or package-manager execution.

## Required Evidence

- The `oxc`-parsed AST node (`Statement` / `CallExpression`) and its span
  for every extracted oracle (`raw_evidence_ref` = `file:line`).
- Repo manifest/lockfile/script evidence for any inferred `verify_command`.
- A named limitation, with sample source and `repair_route`, for every
  unresolved runner / oracle / ownership / bridge.
- Behavioral fixtures demonstrating that each unresolved shape produces a
  limitation and **not** a repair packet.

## Non-Goals

- Not full TypeScript type checking or semantic resolution.
- Not every test framework — only evidence-backed, supported runners.
- Not generated or synthesized tests.
- Not autonomous edits — RIPR inspects and routes; it does not edit code.
- Not a full native bridge graph — cross-language is bounded and fail-closed.
- Not a support-tier promotion — TypeScript stays `preview` until dogfood
  and route-quality justify otherwise.
- Not a re-selection of the parser — `oxc` is adopted (ADR 0008).
- Not a cosmetic rename of existing structs (`TypeScriptTest` etc. stay).
- Not a relocation of the adapter — it stays under
  `crates/ripr/src/analysis/language/typescript/`.

## Acceptance Examples

### A bounded TypeScript repair packet (all fields satisfied)

```yaml
canonical_gap_id: ts-error-variant-017
language: typescript
gap_state: actionable
repair_kind: add_error_variant_assertion
target: test/foo/bar.test.ts
target_test_or_observer_shape: expect(...).toThrow(...)
verify_command: bun test test/foo/bar.test.ts
receipt_command: ripr receipt write ...
allowed_edit_surface: [test/foo/bar.test.ts]
must_not_change: [src/native/binding.rs, public API]
confidence: high
raw_evidence_refs: [test/foo/bar.test.ts:42]
```

### A named TypeScript limitation (a required field is unresolved)

```yaml
gap_state: static_limitation
category: typescript_oracle_helper_gated
why_not_actionable: assertion is hidden behind an unresolved helper
repair_route: analysis/typescript-oracle-helper-resolution
sample_sources: [test/foo/bar.test.ts:42]
unlock_condition: resolve helper return shape or add supported oracle extraction
non_claims:
  - not a repair packet
  - do not invent verify command
  - do not suggest unrelated Rust tests
```

### Unknown runner fails closed

```text
input:  a test file with no resolvable runner (no lockfile/script evidence)
output: limitation typescript_test_runner_unresolved (NOT a packet, NOT an invented `bun test`)
```

## Test Mapping

- `crates/ripr/src/output/gap_decision_ledger/tests.rs::check_output_typescript_repair_packet_becomes_agent_packet_gap_record`
  checks the complete native route.
- `crates/ripr/src/output/agent_seam_packets_tests.rs::typescript_gap_repair_packet_stays_fail_closed`
  checks the refusal boundary. The
  [complete packet fixture](../../fixtures/ts_repair_packet_complete/SPEC.md)
  records the advisory authority carried through public output.
- Real downstream attempts and TypeScript route-quality measurements
  remain separate acceptance conditions.

## Implementation Mapping

The adapter lives at `crates/ripr/src/analysis/language/typescript/`
(decomposed in #1151). This contract is implemented by the wave, in order:

```text
PR 1  (this spec)      adapter contract
PR 2  discovery.rs     package-root / monorepo discovery (enables verify + ownership)
PR 3  runner inference verify_command + typescript_test_runner_unresolved
PR 4  static_limit.rs  TypeScript limitation taxonomy
PR 5  oracle.rs        oracle-metadata hardening
PR 6  owners.rs / related_tests.rs  import + source-to-test ownership v1
PR 7  actionability.rs preview -> actionable repair-packet contract
PR 8  output/lsp/vscode surface projection (packets + limitations)
PR 9  bun_bridge.rs    cross-language bridge inventory (report-only)
PR 10 classifier.rs    cross-language oracle routing
PR 11 bun_bridge.rs    Bun stable-byte profile (consumes the adapter, never forks it)
PR 12 dogfood          real TS evidence-to-repair attempts
PR 13 reports          TypeScript limitation leaderboard + route-quality slice
```

## Metrics

- `typescript_evidence_adapter_contract_status_proposed` — tracks the
  proposed status of this contract until the wave implements and dogfoods
  it. Real capability metrics (packets attempted/improved, unknown-runner
  count, helper-gated count, cross-language unknown-bridge count) are
  introduced by route-quality reports and remain `not_available` until a
  real producer populates them.
- `typescript_limitation_leaderboard_reports` — `ripr reports ts-limitations`
  can aggregate existing check-output limitation evidence by kind without
  rerunning analysis or promoting TypeScript/JavaScript preview authority.
  For each limitation, JSON lists up to three samples in ascending order by
  finding ID, language, file and numeric line. Missing locations sort first
  within their key. Markdown shows the first sample in that order (#9040).
  A findings-bounded input must disclose incomplete counts and rankings in
  both report formats, retain the supplied findings as its denominator, and
  name `RIPR_CHECK_FINDINGS_BYTES=0` as the full-document recovery route.
  Both Markdown reports (`ts-limitations` and `ts-false-actionable`) render
  imported text (paths, finding and case ids, limitation kinds, sources, risk
  classes) through the shared Markdown helpers: `<` does not open raw HTML,
  `@name` (a Next.js `app/@modal/...` path, for example) does not notify an
  account, a `|` or line ending does not split a row, and a backtick does not
  close a code span. The leaderboard's sample location is one code span, so a
  `__tests__` directory keeps its underscores. JSON output is unaffected.
- `language_adapter_typescript_false_actionable_audit` — the checked
  TypeScript-family preview false-actionable audit corpus and the dogfood/report
  projections track whether rows that must remain non-actionable accidentally
  become packet-ready, actionable, or complete-packet-shaped. The metric remains
  advisory and does not promote TypeScript/JavaScript support tiers, gates,
  badge inputs, baselines, or RIPR Zero authority.
