# Fixture Corpus: typescript-verdict-corpus

Spec: RIPR-SPEC-0245 (per-language corpora), with cases drawn from the
RIPR-SPEC-0243 acceptance examples and from test patterns seen in public
TypeScript repositories (re-authored, not copied).

## Given

The authored TypeScript packages under `subjects/` use this repository's
license. They are grouped by test runner below.

- jest (ts-jest): `authored-ts-jest-checkout` (strict and loose matchers,
  boundaries, `toThrow`, mocks, `.not`, `test.each`), `authored-ts-jest-oracles`
  (RIPR-SPEC-0243 oracle examples: snapshots, custom matchers,
  `toMatchObject`, error class and message), `authored-ts-jest-relations`
  (RIPR-SPEC-0243 reach examples: aliased, renamed, default and dynamic
  imports, mocked and unobserved owners), `authored-ts-jest-monorepo` (a
  workspace package), `authored-ts-jest-alias` (a tsconfig `paths` alias) and
  `authored-ts-jest-mined` (default-export objects, test functions passed by
  reference, suite factories, copy-versus-identity equality), plus two
  one-test packages for RIPR-SPEC-0258's committed snapshots:
  `authored-ts-jest-snapshot-unwritten` (no committed `.snap` file) and
  `authored-ts-jest-snapshot-update` (a `jest -u` test script). The two tests
  in `authored-ts-jest-snapshot-effect` compare a returned array and its length.
- vitest: `authored-ts-vitest-orders` (vitest 5) and `authored-ts-vitest-cart`
  (its older cases labeled under vitest 3.2.7; its `package.json` now pins
  4.1.11).
- vitest spec-example cases: `authored-ts-vitest-unnum`, one module and one
  isolated test file per example of RIPR-SPEC-0027 (1, 3, 4), 0095 (2 to 5),
  0097 (2, 3, 5) and 0098 (1 to 3), labeled with vitest 4.1.11. Examples 0027#2,
  0095#1 and 0097#1 and #4 are cited by cases of the subjects above. The
  `ufo` module keeps its edited line out of a ternary on purpose: a ternary
  arm change is RIPR-SPEC-0243 rule 15's question, not the barrel's.
- vitest language shapes: `authored-ts-vitest-shapes`
  (class methods, getters and statics, inheritance, generics, async
  `try`/`catch` and `rejects`, enums, `export *` and `export * as` barrels,
  `as const` tables, nullish chains, default parameters, private helpers,
  generators, arrow-function exports and `reduce`).
- `authored-ts-vitest-origin` checks a getter by its literal key with
  `toMatchObject` (RIPR-SPEC-0250 example 8). Removing lowercase
  normalization preserves the tested hostname. Replacing the input with
  uppercase text makes the same test detect the edit. Both versions ran
  with Node 22.24.0 and Vitest 4.1.11.
- vitest hostile inputs: `authored-ts-vitest-hostile` (a CRLF source, a
  tab-indented source with no final newline, non-ASCII identifiers and
  literals, a single minified line, `it.skip` and `describe.skip` pins,
  assertions that only exist in comments or an uncalled helper, a same-named
  function in an unimported module, a source file that does not parse,
  `it.fails`).
- playwright test: `authored-ts-playwright-units` (`@playwright/test` specs of
  pure functions: `test.describe`, `expect.soft`, `test.step`, `test.extend`
  fixtures, loop-registered tests, `test.fixme`, anchored-regex `toThrow`).
  No browser is launched.
- jest with `experimentalDecorators`: `authored-ts-jest-decorators` (method,
  class and property decorators, wrapped values and unread side effects).
- mocha hooks and nesting: `authored-ts-mocha-hooks` (nested `describe`, `before`
  and `beforeEach` hooks, `done` callbacks, `it.skip` and `describe.skip`,
  chai `closeTo`, `include` and `throw` with a class or message).
- node:test mocks: `authored-ts-nodetest-mocks` (`mock.method`, `t.mock.fn`
  call counts, `assert.match`, `assert.rejects`, `t.skip` inside a test).
- mocha with chai: `authored-ts-mocha-ledger` (`expect` and `assert` styles,
  async tests, `.not`, chai `throw` with a message, `deep` equality, and a
  jest-style `toBe` swallowed by `try`/`catch`).
- node:test: `authored-ts-nodetest-billing` and `authored-ts-nodetest-pricing`
  (`node:assert` strict and legacy, `assert.throws` and `assert.rejects`,
  subtests, `t.assert`).
- node:test operator grid and traps: `authored-ts-grid-<operator>` (seven
  subjects) and `authored-ts-trap-kit`, described below. Run with
  `node --experimental-strip-types --test`.

Every RIPR-SPEC-0243 acceptance example has at least one case. Example 33
(two test files, one mocked) is `jest-spec0243-ex33-two-files-one-mocked`;
examples 34 and 35 are `nodetest-spec0243-ex34-throws-anchored-regex` and
`nodetest-spec0243-ex35-rejects-message-changed`, whose edits change the
message the payload pins. Where an example's test pins the post-change value
(examples 30, 34 and 35), the case pins the stored pre-change value instead,
because corpus tests must pass on the stored package; the static oracle grade
the example is about is the same. The older `nodetest-currency-throws-regex` and
`nodetest-charge-rejects-message` keep the message unchanged and cite no
example. Case ids containing `spec0234` were named before the
TypeScript rules were renumbered; they refer to today's RIPR-SPEC-0243.
Where the spec says "(today X)", the case keeps today's verdict in its
labeling observation; where the mutant run contradicts it, the case scores
it as false and its reasoning names the spec example.

For RIPR-SPEC-0250 example 7, `jest-mined-tomatchobject-name-only`
covers the valid object control. Jest rejects the scalar alternative
before comparing any fields. The adapter tests in the spec's test
mapping check that diagnostic separately.

Each case that labels an acceptance example (hand-numbered or slug-keyed,
RIPR-SPEC-0245) cites it in
`spec_examples`, and `spec-coverage.toml` gates those citations through `spec-examples.lock`.
In scope are RIPR-SPEC-0243, its amendments RIPR-SPEC-0246 to
RIPR-SPEC-0252, RIPR-SPEC-0254, RIPR-SPEC-0256, RIPR-SPEC-0258 and RIPR-SPEC-0262. A case cites an example only when its diff and test have
that example's shape; uncovered examples stay visible in `check`'s coverage
table rather than waived. An example that lists several alternative forms or
outcomes counts as covered when a case labels one of them; the other forms
remain open for later cases without moving the count.

Each subject carries a `ripr.toml` that enables TypeScript beside Rust, the
way a user opts a repository in today.

The three `ts-table-boundary-*` cases (#10617) apply RIPR-SPEC-0243 example 37's
changed `>=` boundary itself rather than a rewrite of it, in new `src/table.ts`
and `test/table.test.ts` files of `authored-ts-grid-boundary`: rows on both
sides of the boundary (`ts-table-boundary-edit`, `credited`), rows only above
it (`-one-sided`) and a loop that leaves before the boundary rows
(`-break`), both `gap`. Each edit was applied by hand and the case's test
command run on the whole package (Node 22.22.0): only the first fails.

Each case is one edit under `cases/` (one changed line, except the
`*-throw-second-replaced-line` and `*-throw-uneven-*-block` cases, which
change a `throw` in the same block as a comment line that is reworded,
deleted or joined by a second one), labeled with
what the package's own tests discriminate. A behavior-preserving rewrite
lists the StrykerJS 10 mutants of the edited line (jest, vitest and mocha
runners; node:test through the command runner) and the outcome of each;
a behavior change is its own single mutant. Labels were taken with Node 22, jest 30.5, ts-jest 29.4,
vitest 5.0.3 (3.2.7 for `authored-ts-vitest-cart`, replayed under 5.0.3), mocha 12.0.3, chai 6.3
and tsx 4.23. The two subjects handed over from the Python corpus thread
(`authored-ts-nodetest-pricing`, `authored-ts-vitest-cart`) list hand-applied
mutants instead of Stryker's, except their five boundary rewrites, which list
Stryker's mutant set. All 185 mutant outcomes were then replayed by
applying each mutant by hand and running the case's test command; every one
agreed. The `*-throw-second-replaced-line` and `*-throw-uneven-*-block`
cases (#7524) came later and were labeled by running `npx mocha` on the
stored and the edited package. The twenty spec-coverage cases added after
the ledger (#7650) were labeled the same way: each behavior change was
applied by hand and the case's test command run on the whole stored and
edited package (Node 22.22.0, tsx 4.23.15, jest 30.5.2, ts-jest 29.4.14,
typescript 5.9.3). The four `jest-mined-*-bound-local`, `-error-twice` and
`-name-only` rewrites list, hand-applied, the mutant set StrykerJS listed
for the same line in `jest-mined-tobeinstanceof` and
`jest-mined-tomatchobject-field`. The 37 `*-spec0246-*` to `*-spec0256-*`
cases added after them were labeled the same way, in new source and test
files so no older case's truth could move; the five
`jest-spec0249-ex0[3-8]-*` rewrites list, hand-applied, the same StrykerJS
set for their `if` line (with the block and string mutants a one-line `if`
adds), `jest-spec0248-drop-literal-zero` lists the arithmetic mutant
StrykerJS makes of its `+`, and the `vitest-spec0254-*` cases ran vitest
4.1.11, the version the cart subject's `package.json` pins today; the cart's
older cases keep the 3.2.7 labels recorded above. In `jest-spec0246-ex09-async-foreach` no test reports a failure:
the discarded async callback's failing `expect` is an unhandled rejection
that ends the jest process with exit code 1. The test command fails, which
is what counts as detection, but no test is named as failing, and the case's
`failing_test` says so rather than naming the test whose callback raised it
(#7734).

The two `jest-then-owner-*` cases (#9354) add multiline and namespace-member
calls in separate source/test files. Their whole expanded Jest package passed
33 tests and four snapshots under Node 24.19.0, Jest 30.5.2, ts-jest 29.4.15
and TypeScript 5.9.3. Each hand-applied reducer edit (initial sum 0 to 1)
failed only its own test at the value assertion (expected 30, received 31),
and restoration passed again. Both `.then` calls carry rejection handlers;
rule 4 abstains as `static_unknown` rather than claiming a static oracle.
Generic-call and `this`-member boundaries retain the unit coverage from #9519;
these corpus rows exercise bare multiline and namespace-import member calls.

The original `jest-spec0258-*` cases were labeled the same way.
Their two own subjects exist because each one's whole-package state is the
point: a missing snapshot fails every `jest --ci` run of the unedited
package, so `authored-ts-jest-snapshot-unwritten` runs `jest --ci=false`,
where each run, started from the committed package without a `.snap`
file, writes the entry from what the code returns; and
`authored-ts-jest-snapshot-update` is labeled through `npm test`, which runs
its `jest -u` script and rewrites the committed entry.
`authored-ts-jest-snapshot-projects` roots a `projects` entry at a
project config whose `snapshotResolver` sends snapshots to another
directory, so `npm test` writes a fresh entry and passes the edited package
(a non-CI run: under `CI=true` jest implies `--ci` and fails the unedited
package too); `authored-ts-jest-snapshot-inline-projects` keeps a plain
inline `projects` object that moves nothing, so the committed entry fails
the edit.

For RIPR-SPEC-0258 example 9, `authored-ts-jest-snapshot-effect` commits
two Jest snapshots. Each edit changes one pushed message from `sent 7` to
`shipped 7`. The snapshot of the array returned by `Outbox.send` fails.
The snapshot of `enqueue([], 7).length` still reads 1. Both calls run, and
the difference is which part of the result the snapshot checks.

The 28 `shape-*`, 8 `deco-*`, 12 `pw-*` and 15 `hostile-*` cases are all
`behavior_change` edits: each edit is its own single mutant, applied by hand
to the whole stored package, and the case's test command (`npx vitest run`
`npx jest --ci --runInBand` or `npx playwright test`) was run on the stored
package (green) and the edited package (Node 22.22.0, vitest 4.1.11, jest
30.5.2, ts-jest 29.4.14, @playwright/test 1.62.1, typescript 5.9). A mutant
counts as detected when that command fails. Skipped tests (`test.fixme`,
`it.skip`) report as skipped, not failed. These cases record ripr's verdict on
the day they were added, including the false verdicts; those rows are the
point of the cases.

## Layout

The per-record layout of RIPR-SPEC-0219: `corpus.json` holds the header,
each subject is `subjects/<subject_id>.json` beside its package, each case
is `cases/<case_id>.json` beside its `cases/<case_id>.diff`, and the
expected state is one `expected/rows/<case_id>.json` per case. Each
behavior-preserving mutant names its `mutated_line`, the anchor line with
the mutant applied, which is the line the replay below wrote. Test commands
are the npm commands each case ran and failing tests are test titles, so
`verdict-corpus relabel`, which replays cargo commands, does not run on this
corpus.

`authored-ts-grid-<operator>` (seven subjects) cross each mutation-operator
class with five node:test styles (exact pin, table loop, property loop,
helper-wrapped assert, no assertion; returns adds a startsWith case), one
function per style. `authored-ts-trap-kit` holds false-credit traps (`if
(false)`, `test.skip`, `{ todo: true }`, a foreign platform guard, a helper no
test calls, assertions on inputs, a swallowed `AssertionError`, a tautology, a
truthy-only `assert.ok`, an empty table loop, a swallowing wrapper, a mock
checked without arguments, a sibling arm, and an unawaited promise whose late
rejection node:test still fails), each paired with a control. These subjects run
under `node --experimental-strip-types --test` with no installed packages.

## When

`cargo xtask verdict-corpus check --language typescript` applies each edit
to a run-owned copy, runs `ripr check --json`, and projects the anchored
findings to one verdict. The required gate's `verdict-corpus check-all`
checks this corpus with every other.

## Then

Each case scores as ideal, abstained, false actionable, false exposed, or
false silent, and every row must equal its file under `expected/rows/`.

## Must Not

- Run mutation testing, a JavaScript test runner, `npm install`, or network
  access. The subjects carry no `node_modules`.
- Treat the rates as a population estimate for TypeScript code.

## Known labeling caveat

StrykerJS's vitest runner, with vitest 5, reported mutants that only a test
inside a `describe()` block detects as not detected. `authored-ts-vitest-orders` therefore keeps
its tests at the top level. Run through the command runner on
`authored-ts-vitest-cart`, Stryker reported every mutant of
`ts-vitest-bulk-threshold` as not detected although each fails a plain
`vitest run`; that case records the replayed outcomes. The replay confirmed
every label.

## Refreshing

When a ripr change moves a verdict, `check` fails and names each moved row.
Re-run the case's mutants against the stored subject before re-blessing with
`cargo xtask verdict-corpus bless --language typescript`.

## Relabel history

The awaited-root repair of 2026-10-13 (RIPR-SPEC-0243 rule 1) moves only
`nodetest-spec0234-ex23-await-test` from `limited` / `no_static_path` to
`credited` / `exposed`. The original subject, runtime label and labeling
observation are unchanged. A fresh Node v24.19.0 / tsx 4.23.15 replay passed
all 13 baseline tests and failed only `price` after changing `amount - 10`
to `amount - 20`, with actual 130 versus expected 140. The row records that
its static verdict changed since labeling.

The boundary relabel of 2026-10-04 (#6686, `a985857`) moved twelve
boundary cases: their `behavior_preserving_rewrite` edits became operand
swaps such as `age >= 18` to `18 <= age`, which are equivalent for every
input including fractions and NaN, and their mutants were re-listed for
the new line and replayed. The layout migration that followed
(per-case files, `mutated_line` from the replayed lines) moved no row.

## Stage-class runtime controls (#12922)

The final finding is constructed from the `TsLadderVerdict` in
`language/typescript/classifier.rs`, after `ts_apply_post_ladder_rules` and
infection refinement. The refinement supplies `reachable_unrevealed` when
`ts_unentered_guard` establishes that no related call enters the changed arm,
and `infection_unknown` when `ts_unmodeled_infection` recognizes a shape whose
infection is not modeled. It does not supply `propagation_unknown`; that class
has a zero-floor waiver. The landed floating-promise controls in
`typescript/tests/unemitted_stage_unknown_tests.rs` require `static_unknown`
and distinguish it from the awaited exposed control. A future propagation
producer needs runtime corpus cases and a positive floor, not a symmetry edit.

The positive emitted-class floors each require two tagged runtime cases:
`ts-stage-coupon` and `ts-stage-zero` leave their changed arm unentered;
`ts-stage-literal` and `ts-stage-fallback` change positive values hidden by a
truthy assertion. All four edits pass their collected node:test tests, so their
single behavior-change mutant truth is `not_discriminated`. Additional zero
and alternate mutants in `runtime-stage-12922.json` challenge those explanations
but are not substituted for the single-mutant corpus labels. No runtime
failure is an import, syntax or setup error. The existing
`typescript_infection_shapes` fixture pins both emitted classes and an entered
arm control. Its goldens and these rows are separate static observations;
runtime truth is never derived from the analyzer class.

The corpus stage-axis test checks each tag against its pinned row and requires
a runtime survivor. `verdict-corpus check` then exercises the current analyzer
against those rows, so changing a tag or blessing exposed cannot retain this
coverage claim.

The TypeScript forced-exposed experiment is retained in
`stage-control-12922.json`: changing only the unresolved-assertion class arm
to `Exposed` fails the landed floating-resolves control (three other controls
pass), and the source is restored byte-for-byte afterward.
