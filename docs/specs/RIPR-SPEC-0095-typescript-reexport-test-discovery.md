# RIPR-SPEC-0095: TypeScript Bounded Re-Export Test Discovery

Status: accepted

## Problem

ripr reported `no_static_path` for tests that genuinely exercise a changed
TypeScript function but import it through a barrel-file re-export (e.g.,
`src/index.ts` re-exports `isRawNetworkError` from `src/util.ts`). This is
the single biggest cause of false `no_static_path` on real TypeScript repos —
barrel-file re-exports are the standard public API pattern in TypeScript.

Concrete repro (Ky-style):

```
src/util.ts      exports function isRawNetworkError(error: unknown): boolean
src/index.ts     export { isRawNetworkError } from './util'
test/util.test.ts  import { isRawNetworkError } from '../src/index'
                   expect(isRawNetworkError(new Error())).toBe(true)
```

Before this spec: `no_static_path`, 0 related tests.
After: `exposed`, 2 related tests, `relation_reason: re_export_chain_followed`.

Second repro (unjs/ufo eb29945 / 5cd9e67): the test imports through the
package DIRECTORY, whose index is a star barrel:

```
src/utils.ts       export function withoutBase(input, base) { ... }
src/index.ts       export * from "./utils";  (plus other `export *` lines)
test/base.test.ts  import { withBase, withoutBase } from "../src";
```

The first slice resolved `../src` to module `src`, which matched no barrel, so
every changed line read `no_static_path` with 0 related tests.

## Behavior

### Bounded re-export tracing

When checking test → owner, the adapter resolves the name the test imports
through the in-repo re-export graph and credits the test when the chain lands
on the changed owner's own export:

```
test file imports N from module B
  →  B: `export { N } from './A'`, `export { M as N } from './A'`,
        or `export * from './A'` (A must itself export N)
  →  ... at most MAX_REEXPORT_HOPS (4) hops ...
  →  owner module: declares and exports the changed owner as N
                   (`export function N`, `export const N`, `export { N }`,
                   `export { local as N }`, or `export default` reached
                   through `export { default as N } from`)
```

Module specifiers resolve relative to the importing file (or through tsconfig
`paths` when that option is enabled). A directory specifier (`'../src'`,
`'../src/'`) resolves to `src/index` only when no `src.ts`-style file module of
the same name exists — the TypeScript/Node lookup order. A test that imports
the owner directly through such a directory specifier (owner declared in
`src/utils/index.ts`, test imports from `'../src/utils'`) is credited through
the same relation.

The `ReExportIndex` is built in Phase 1 (alongside `all_owners`, `all_tests`)
from the non-test workspace sources. Per module it records named re-exports
`(module, exported_name) → (original_name, source_module)`, the module's own
rename exports as self-hops, `export *` edges, the names the module exports
from its own declarations, and the set of known workspace modules.

### Namespace re-exports

`export * as units from './units'` binds the namespace object of
`./units` under the exported name `units`. A test that imports `units` by
name from the barrel and calls `units.cmToIn(...)` runs the same code as
`import * as units from './units'`, so the analysis reads it that way: the
index records `(module, name) -> target module` per namespace export, and
after the index is built every named import whose chain resolves to a
namespace export is replaced in the test's import list by the namespace
import of the target module. Every namespace-receiver rule (owner call
reach, identity, shadowing, observation, the literal pins) then applies
unchanged, and the relation is disclosed as `re_export_chain_followed`
because the call reaches the owner through the barrel. The chain follows
the same bounds as a named export: named re-exports of the namespace name
(`export { units } from './inner'`) and star hops are followed within
`MAX_REEXPORT_HOPS`; two star sources that bind the name to different
modules (or one source binds it as an ordinary export), a cycle, a mocked barrel or target, and an unresolvable mock
specifier leave the import as written. A body-local `units`, an enclosing
scope that rebinds it, and `export type * as` bind no namespace value.

### Classes through a barrel

A test that imports a CLASS through a barrel (`import { Url } from '../src'`
where `src/index.ts` has `export * from './url'`) constructs and calls the
same code as `import { Url } from '../src/url'`. After the index is built,
every named import whose bounded chain lands on a class declared in the
workspace (a name an owner of that class carries, or a module whose default
export is a class) is replaced in the test's import list by the direct import
of the declaring module, so the receiver, constructor and static-call
relations, and every guard that reads the test's imports, see the binding
they already trust for a direct import (#13592 B3). The chain is the one a
function owner follows: `MAX_REEXPORT_HOPS`, mock-aware, ambiguity-failing.
The relation is disclosed as `re_export_chain_followed`, never as a direct
import. An import is left as written when the chain is mocked, ambiguous,
cyclic or over-deep, lands on a type or on a function or constant of an
unchanged file, lands on a
different module than the owner's, or is a namespace, default or type-only
import of the barrel. A body-local or enclosing-scope rebinding of the class
name, a computed or reassigned constructor, and a class used only in type
position still bind no construction, because the unchanged receiver rules
apply to the rewritten import.

In diff mode the top-level functions and constants of the changed files are
followed the same way (#23616), so `import { LIMIT } from '../src'` or `from
'@x/a'` observes a changed `export const LIMIT = 5` as a direct import does.
A function reached this way still discloses `re_export_chain_followed`; a
constant reads `module_value_reference`, as it does through a direct import.

Illustrations (fixture-backed; not numbered acceptance examples, which the
runtime-labeled verdict corpus covers one for one):

```
credited:   owner get origin() of class Url in src/url.ts
            barrel src/index.ts — export * from './url'
            test   import { Url } from '../src/index'; new Url(..).origin
            Before no_static_path; after exposed, re_export_chain_followed

not credited: the same test, but the barrel is export * from './other'
            (another class Url) — stays no_static_path, 0 related tests
```

### Fail-closed bounds

- A chain longer than `MAX_REEXPORT_HOPS` (4) hops is not followed.
- A re-export cycle contributes no binding and terminates.
- A star hop forwards a name only when the target module (or its bounded star
  closure) exports it; a module-private function is never forwarded.
- A name exported by two star sources with different bindings is ambiguous
  and not credited.
- A resolved star source whose export facts are unavailable (not discovered,
  unreadable, over a read/parse budget, or unparsable) is unresolved, not an
  empty export set. Losing that source cannot make a sibling's binding unique.
  Successfully parsed empty modules still establish absence. Explicit local
  and named exports retain their precedence over star exports.
- `export *` never forwards `default`.
- A local export of the name in an intermediate module shadows its star
  sources.
- Type-only re-exports (`export type { N } from`, `export type * from`,
  `export type * as ns from`) and non-relative package specifiers
  (node_modules) are NOT followed. `export * as ns from` is followed only as
  a namespace (see above): it never forwards named exports.
- A call through a default import can reach the original default-exported
  function when the barrel explicitly forwards its default binding. For example,
  `export { default, default as pick } from './owner.js'` exposes the same
  function through both imports. The default call carries
  `re_export_chain_followed` when the bounded chain identifies the owner.
- An `import * as ns from './barrel'` namespace import of the barrel itself
  is not followed through re-export chains.
- A test body that redeclares the imported local name (`const N = ...`) calls
  the shadow, not the owner, and is not credited.

### Honesty bar

The re-export chain MUST resolve to both the correct source file AND the
correct function name. A same-name function in a different file that is
re-exported by the same barrel MUST NOT be credited (name-collision guard).
A test that imports only a different name from the barrel that forwards the
changed owner MUST NOT be credited: sharing a barrel is not a relation.

### Disclosure

When a test is credited via a re-export chain, the `RelatedTest` entry MUST
carry:

```json
"relation_reason": "re_export_chain_followed",
"relation_confidence": "medium"
```

The `medium` confidence reflects that the chain is explicit in-source but
involves indirection that ripr cannot verify at runtime.

### Jest `testMatch` anchoring (#18845)

A runner config can name test files the filename conventions do not (#17394).
Jest tests `testMatch` globs against the absolute test path, so the reader
admits a Jest entry only where it can match one: it starts with `<rootDir>/`,
or an expansion of it, after a leading `./` and at most two `*/` segments,
starts with `**/`. Each leading `*/` asks for one more directory above the
file; two hold for any checkout below the filesystem root, and a longer run
depends on where the checkout lives, so it is left unread. Any other relative expansion such as `src/**/tests.ts` selects no file
and supplies no test relationship. Vitest `include` stays relative to the
config directory.

## Required Evidence

- Fixture `typescript_reexport_single_hop`: owner changed, single-hop barrel
  re-export, test imports from barrel → must produce `exposed`,
  `relation_reason: re_export_chain_followed`.
- Fixture `typescript_reexport_no_false_credit`: barrel re-exports same name
  from a DIFFERENT file → must stay `no_static_path`, 0 related tests.
- Fixture `typescript_reexport_two_hop_limit`: two-hop named chain within the
  hop bound → must produce `exposed`, `relation_reason: re_export_chain_followed`.
- Fixture `typescript_reexport_directory_star_barrel`: the ufo shape (directory
  import of a star barrel) → must produce `exposed`,
  `relation_reason: re_export_chain_followed`.
- Fixture `typescript_reexport_barrel_other_name`: the test imports only
  another name from the barrel that forwards the changed owner → must stay
  `no_static_path`, 0 related tests.
- Fixture `typescript_reexport_class_receiver`: a class imported through a
  star barrel, constructed and read through a getter → must produce `exposed`,
  `relation_reason: re_export_chain_followed`.
- Fixture `typescript_reexport_class_receiver_no_false_credit`: the barrel
  forwards a same-named class of a DIFFERENT module → must stay
  `no_static_path`, 0 related tests.
- Unit tests in `class_barrel_reexport_tests` for the getter, constructor and
  static owners through star, named, renamed, nested and default barrels, and
  the same-named class, ambiguous star, mocked module, shadowed name,
  type-only, computed or reassigned constructor, sibling-export and namespace
  controls.
- Unit tests in `reexport_chain_tests` for the over-bound chain, cycle,
  ambiguous star, non-exported star target, file-module-over-index, and
  shadowed import controls.
- Fixture `typescript_reexport_unparsed_star` and CLI read-cap controls ensure
  unavailable star siblings cannot retain positive owner or namespace credit.
- `cargo xtask goldens check` must pass for all fixtures.

## Non-Goals

- Chains beyond `MAX_REEXPORT_HOPS`.
- Following a module's own `import { x } from './a'; export { x }` re-binding
  (under-credited, fail-closed).
- Inferring a default binding from a star export or computed import, and
  following `import * as ns` of a barrel (`ns.units.f(...)`).
- Package-graph resolution (no node_modules, no tsc, no package.json
  `exports`/`main` lookups).

## Acceptance Examples

1. Single-hop credit (must credit via re-export chain):

   ```
   owner:              isRawNetworkError in src/util.ts
   barrel:             src/index.ts — export { isRawNetworkError } from './util'
   test import:        import { isRawNetworkError } from '../src/index'
   test assertion:     expect(isRawNetworkError(e)).toBe(true)

   Before fix:         no_static_path, 0 related tests
   After fix:          exposed, 2 related tests,
                       relation_reason: re_export_chain_followed,
                       relation_confidence: medium
   ```

2. No-false-credit control (must stay no_static_path):

   ```
   owner:              isRawNetworkError in src/util.ts
   barrel:             src/index.ts — export { isRawNetworkError } from './other'
   test import:        import { isRawNetworkError } from '../src/index'

   After fix:          no_static_path, 0 related tests
                       (chain resolves to src/other.ts, not src/util.ts)
   ```

3. Two-hop chain (credited within the bound):

   ```
   owner:              isRawNetworkError in src/util.ts
   chain:              index.ts → errors.ts → util.ts  (two named hops)
   test import:        import { isRawNetworkError } from '../src/index'

   After:              exposed, 1 related test,
                       relation_reason: re_export_chain_followed
   ```

4. Directory star barrel (unjs/ufo shape):

   ```
   owner:              withoutBase in src/utils.ts
   barrel:             src/index.ts — export * from './url'; export * from './utils'
   test import:        import { withoutBase } from '../src'

   Before:             no_static_path, 0 related tests
   After:              exposed, 2 related tests,
                       relation_reason: re_export_chain_followed
   ```

5. Barrel other-name control (must stay no_static_path):

   ```
   owner:              applyDiscount in src/a.ts
   barrel:             src/index.ts — export { applyDiscount } from './a'; export * from './b'
   test import:        import { formatCents } from '../src'

   After:              no_static_path, 0 related tests
   ```

## Test Mapping

- `fixtures/typescript_reexport_class_receiver/` — golden fixture for a class
  reached through a barrel.
- `fixtures/typescript_reexport_class_receiver_no_false_credit/` — golden
  fixture for the same-named-class guard.
- `crates/ripr/src/analysis/language/typescript/tests/class_barrel_reexport_tests.rs`
  — classes through a barrel: positive owners and every fail-closed control.
- `fixtures/typescript_reexport_single_hop/` — golden fixture for single-hop credit.
- `fixtures/typescript_reexport_no_false_credit/` — golden fixture for name-collision guard.
- `fixtures/typescript_reexport_two_hop_limit/` — golden fixture for a
  two-hop chain within the bound.
- `fixtures/typescript_reexport_directory_star_barrel/` — golden fixture for
  the directory star barrel.
- `fixtures/typescript_reexport_barrel_other_name/` — golden fixture for the
  barrel other-name control.
- `crates/ripr/src/analysis/language/typescript/tests/reexport_chain_tests.rs`
  — `ReExportIndex::build` + `find_related_tests` over real sources for
  positive chains and every fail-closed bound.
- `crates/ripr/src/analysis/language/typescript/tests/namespace_reexport_tests.rs`
  — namespace re-exports: file and index barrels, star and named hops, a
  namespace of another module, another member, a mocked barrel or target,
  a shadowing local, an ambiguous or cyclic chain and a type-only export.
- `fixtures/typescript-verdict-corpus` pins it:
  `shape-barrel-namespace-reexport` reads `credited` (with RIPR-SPEC-0247
  rule 6 for its `toBeCloseTo` oracle).
- `crates/ripr/src/analysis/language/typescript/tests.rs` — unit tests for
  `ReExportIndex::from_parts`, `ReExportIndex::resolve_to_owner`, and
  `find_related_tests` with re-export index.
- `crates/ripr-contract/src/domain/evidence/tests.rs` — `relation_reason_labels_are_stable_contract_terms`
  includes `ReExportChainFollowed`.

## Implementation Mapping

- `crates/ripr-contract/src/domain/evidence.rs`: `RelationReason::ReExportChainFollowed` variant.
- `crates/ripr/src/analysis/language/typescript/types.rs`:
  `TypeScriptRelationKind::ReExportChainFollowed` variant.
- `crates/ripr/src/analysis/language/typescript/related_tests.rs`:
  - `ReExportIndex` struct with `empty()`, `from_parts()`, `build()`,
    `resolve_to_owner()`, and the bounded `resolve_export()` walk;
    `MAX_REEXPORT_HOPS`.
  - `owner_call_relation` — checks the re-export chain after the direct and
    import relations, with the body-local shadow guard.
  - `find_related_tests` — calls `ts_relation_to_domain()` to populate
    `relation_reason` and `relation_confidence` for all relation kinds.
  - `ts_relation_to_domain()` — new mapping fn.
  - `ReExportIndex::rewrite_class_barrel_imports` /
    `with_class_barrel_imports` and `ExportedClasses` — rewrite a barrel
    import of a workspace class to the declaring module through the same
    bounded `resolve_export` walk; `class_import_followed_barrel` makes the
    receiver and class-method relations disclose the hop.
- `crates/ripr/src/analysis/language/typescript/classifier.rs`:
  `classify_change` accepts `reexport_index` parameter.
- `crates/ripr/src/analysis/language/typescript/mod.rs`:
  builds `ReExportIndex` in Phase 1 and passes it to `classify_change`.

## Metrics

- `typescript_reexport_single_hop_credits_via_barrel`: fixture
  `typescript_reexport_single_hop` produces `exposed` with at least 1 related
  test carrying `relation_reason: re_export_chain_followed` (validated by
  `cargo xtask fixtures typescript_reexport_single_hop`).
- `typescript_reexport_no_false_credit_stays_no_path`: fixture
  `typescript_reexport_no_false_credit` produces `no_static_path` with 0
  related tests (validated by `cargo xtask fixtures typescript_reexport_no_false_credit`).
- `typescript_reexport_two_hop_credits_within_bound`: fixture
  `typescript_reexport_two_hop_limit` produces `exposed` with 1 related test
  carrying `relation_reason: re_export_chain_followed` (validated by
  `cargo xtask fixtures typescript_reexport_two_hop_limit`).
- `typescript_reexport_directory_star_barrel_credits`: fixture
  `typescript_reexport_directory_star_barrel` produces `exposed` with related
  tests carrying `relation_reason: re_export_chain_followed`.
- `typescript_reexport_barrel_other_name_stays_no_path`: fixture
  `typescript_reexport_barrel_other_name` produces `no_static_path` with 0
  related tests.
- `typescript_reexport_class_receiver_credits_via_barrel`: fixture
  `typescript_reexport_class_receiver` produces `exposed` with a related test
  carrying `relation_reason: re_export_chain_followed`.
- `typescript_reexport_class_receiver_same_name_stays_no_path`: fixture
  `typescript_reexport_class_receiver_no_false_credit` produces
  `no_static_path` with 0 related tests.

Class-receiver credit stays fail-closed on direct imports as well (#13726): a
changed constructor is related by bare class name only when the test has no
import binding of that name or the binding resolves to the owner's module, a
named-import alias (`import { Url as Link }`) of the owner's class is credited,
and a getter the test spies, mocks or reassigns withholds observation credit.
A bare class name that the test body or an enclosing scope declares itself
(`const Url = class {}`, `class Url {}`, a parameter) is never credited. A
default-exported class is reached only through its default import; a named
import spelled like the class names a different export and is withheld. Namespace
members (`new shop.Url()`) are not credited. Remaining limit: import shapes the
extractor does not record in `imports_in_file` (`import Url = require(...)`,
`const { Url } = await import(...)`, `import(...).then`) keep the bare-name
fallback, and an unexported `class Url` aliased away by `export { Other as Url }`
cannot be told apart from the owner without the module's export table.
