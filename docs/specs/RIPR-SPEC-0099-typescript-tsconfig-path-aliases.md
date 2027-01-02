# RIPR-SPEC-0099: TypeScript tsconfig.json Path-Alias Resolution

Status: accepted

Owner: product / swarm

Created: 2026-06-14

Linked issues:

- None

Linked PRs:

- None yet

Support-tier impact:

- Default-on improvement for TypeScript preview analysis (opt-out via
  `[typescript] resolve_tsconfig_paths = false`):
  `@/owner`-style aliased imports can now be credited as ownerâ†”test links
  instead of silently producing `no_static_path`. Language status stays
  Preview; no tier change.
  Claim boundaries and tier labels remain governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- No new crates, binaries, or LSP servers.
- New module: `crates/ripr/src/analysis/language/typescript/tsconfig.rs`.
- New config key: `[typescript] resolve_tsconfig_paths` (default `true` after the amendment; originally `false`).
- No schema version bump. `typescript_path_alias_unresolved` is additive
  evidence on existing findings; it does not change the JSON schema version.
- Register this spec in `policy/doc-artifacts.toml`.

## Problem

The TypeScript adapter resolves import specifiers relative-only.
`normalized_relative_import_module` (in `related_tests.rs`) returns `None`
for any specifier that does not start with `./` or `../`. Consequently,
a test that imports the owner via a tsconfig `paths` alias (e.g.
`import { applyDiscount } from '@/owner'`) is NEVER credited as an
ownerâ†”test link â€” the finding stays `no_static_path` with an empty
`related_tests` list. This is a false result: the test may have a strong
`toBe` oracle that would otherwise flip the finding to `exposed`.

Compound problem: the false `no_static_path` is SILENTLY dishonest. It
reads as "you have no tests," giving the user no hint that the gap is an
alias-resolution artifact rather than an actual coverage hole.

## Solution

### 1. Config switch (default ON; amended)

Amendment: the default is now ON. `@/owner`-style aliases are near-universal in
real TypeScript projects (Vite, Next, tsconfig `paths`), so the original
default-OFF made nearly every aliased test read as a false `no_static_path`.
Resolution stays explicit-source-only (one alias hop to a unique workspace
file, per section 2), so the fail-closed boundary is unchanged. An explicit
`resolve_tsconfig_paths = false` restores the original behavior and the
always-on disclosure in section 4 still fires.

Original rationale (kept for history):

Add `[typescript] resolve_tsconfig_paths = false` to the ripr config model.
The feature was originally opt-in because tsconfig path resolution without running the
TypeScript compiler is inherently approximative and honesty-risky. The original default
OFF preserved the existing conservative behavior; the amendment above flips it to ON.

### 2. Single-hop alias loader (`tsconfig.rs`)

`load_alias_map(root: &Path) -> Option<TsAliasMap>` reads
`root/tsconfig.json` then `root/jsconfig.json`. It is **fail-closed** on
every ambiguity:

- Missing file, JSONC parse error, or a config chain that sets neither `compilerOptions.baseUrl` nor `compilerOptions.paths` â†’ `None`.
- `references` are read one level deep (see the solution-style amendment below); a `references` entry that cannot be read exactly fails closed. `extends` chains are followed up to 8 hops when every target is a relative (`./`, `../`) path naming a regular, non-symlinked file inside the workspace root (#11204): bases merge first, a declared `paths` object replaces the inherited one whole (as `tsc` treats it, even when empty), and `baseUrl` is the nearest declaration, anchored at the directory of the config that declares it (as `tsc` resolves an inherited `baseUrl`). `paths` templates resolve against that anchored `baseUrl`. A `baseUrl` with `..` segments is accepted when its anchored location stays inside the workspace; one that escapes it or is absolute keeps the named limitation. A target without a `.json` suffix tries `<target>.json` first, as `tsc` does. An explicit `null` `baseUrl` or `paths` clears the inherited value. Package-name bases, bases outside the root or reached through a symlinked file or directory, cycles (at any depth), over-deep chains, and missing or invalid targets fail closed, except that an unfollowable base (never a cycle) is ignored when the extending config itself declares a non-null `baseUrl` and `paths`, because nothing it could inherit changes alias resolution.
- A `paths` value array is `tsc`'s fallback list and is walked in order: the
  first template whose candidate is exactly one workspace file wins. A later
  template is reached only when every earlier candidate is provably absent:
  its directory holds no entry named `<stem>` or `<stem>.<anything>`, where
  `<stem>` is the candidate's last segment up to its first `.`, compared
  without regard to case. That rules out a declaration file (`owner.d.ts`,
  `style.d.css.ts`), any other extension `tsc` may load, a directory it would
  search for an index or `package.json`, and a differently-cased file a
  case-insensitive host would open. A candidate counts as a workspace file
  only when a directory listing shows every component in exactly the spelling
  the import produces, and a missing directory counts as absent only when no
  component on the way exists in another letter case. The answer is then the
  same on a case-sensitive and a case-insensitive checkout (#16385). An earlier
  candidate that is ambiguous, unsafe (above the workspace root/absolute), multi-`*`, non-relative
  without a `baseUrl`, or present in a form this reader does not model ends
  the walk unresolved.
- A candidate listed only in another letter case is a file a case-insensitive
  host opens, so it keeps its target unresolved; it is never skipped in favour
  of a lower-priority extension or a later template. A directory that exists
  only in another letter case proves nothing about its contents.
- A template written with an extension names a file and tries only the
  extensions `tsc` substitutes for it: `.js` tries `.ts`, `.tsx`, `.js`, `.jsx`;
  `.jsx` tries `.tsx`, `.jsx`; `.mjs` tries `.mts`, `.mjs`; `.cjs` tries `.cts`,
  `.cjs`; a TypeScript extension tries itself. `generated/*.mjs` beside
  `generated/owner.ts` does not resolve, and the same-stem file still ends a
  fallback walk.
- Under `node16`/`nodenext` (or an unrecognized or unfollowed module
  resolution) an ES-module importer does not extension-search an extensionless
  substitution and a CommonJS importer does. The importer's format is not
  modeled, so an extensionless match that has a later template ends the walk
  unresolved. The last template, and any template written with an extension,
  resolve as before.
- `\` in a substituted target is a separator, as in `tsc`.
- The directory listings a fallback walk reads join the alias cache digest:
  for each template that has a later one, the tree under the part before its
  `*`, or its own directory and the directory it may name. A generated or
  declaration file appearing at an earlier target therefore invalidates facts
  a long-lived process holds in memory although no indexed source changed.
  (The persisted store never holds a file with an `export ... from`.) Past 50,000 listed entries the
  listings are not fingerprinted and every fallback list stays unresolved.
- Empty `paths` value array, an unresolved fallback walk, or a template with more than one
  `*` â†’ retain the literal/single-wildcard key as an unresolved blocker. A
  broader alias must not take over the blocked key's imports.

Amendment (#12760): `paths` without an effective `baseUrl` is a valid config
(`tsc` 4.1 and later; the create-next-app default). Its templates resolve
against the directory of the config that DECLARES `paths`, the selected config
or the `extends` base it was inherited from. `tsc` rejects a template that is
not relative in that case (TS5090), so a template that does not start with
`./` or `../` retains its key as an unresolved blocker: the import stays
unresolved and cannot fall through to a broader alias or a workspace package.
An explicit `baseUrl`, own or inherited, anchors the templates exactly as
before. A config that declares `paths` without `baseUrl` is not
self-sufficient: an `extends` base the loader cannot follow could supply the
`baseUrl`, so that chain still fails closed. The map records the config files
it was compiled from (the selected config and the bases it followed, minus
any config whose effective `paths` are not the ones the map states: a base
whose own `paths` were replaced, or a config that inherits them); extraction-gap scoping in
`gap_reach.rs` exempts only those, so a sibling `tsconfig.spec.json` or the
unselected `jsconfig.json` that remaps resolution keeps
`typescript_test_extraction_partial` disclosed.

Amendment (solution-style `references`): the Vite template keeps `paths` in a
`tsconfig.app.json` that a solution-style root (`"files": []` plus
`references`) points at. `tsc` compiles each referenced project with that
project's own options, so the loader compiles every referenced config that
sits in the SAME directory as the selected config into its own project map
(its own `extends` chain, `baseUrl` and `paths` anchors). Project membership
(`include`/`files`) is still not modeled. A specifier therefore resolves only
when every project whose `paths` keys claim it resolve it to the same file,
and no project without a claim could resolve it another way: as a workspace
package, or, when that project has a `baseUrl` in effect, as anything sitting
at the specifier under that anchor (the fallback-array absence proof is
reused). Otherwise it stays unresolved and disclosed. Extraction-gap scoping
keeps its workspace-wide disclosure when a `baseUrl` is in effect for a
modeled config, because bare specifiers under that anchor are not modeled. A solution-style config
(`"files": []`, no `include` entries, no `extends`) compiles no file, so its own
`paths` are not a project; any other referencing config is one. A referenced
config in a different directory is checked but not consulted: its importers
are governed by the nearest-config rule of the #12754 amendment. The whole
config fails closed when `references` is not an array of `{ "path": ... }`
entries, has more than 32 entries, names a target that is not a regular
non-symlinked file inside the workspace (`<path>` when it ends in `.json`,
else `<path>/tsconfig.json`, as `tsc` reads it), or names a same-directory
project that is unreadable, cannot be compiled, or has `references` of its
own. `references` on an `extends` base are ignored, since `tsc` never
inherits them. The referenced project configs join the map's compiled-config
identity, so extraction-gap scoping exempts them and nothing else.

`TsAliasMap::resolve(specifier) -> Option<PathBuf>` returns a workspace-
relative path ONLY when ALL of:

1. Specifier is non-relative (does not start with `./` or `../`).
2. An exact key matches, or there is a unique matching single-`*` key with
   the longest prefix before `*`. Exact keys take priority over all globs.
3. Walking the matched value array in order, every template before the
   winning one names a location where provably nothing exists.
4. The winning template has at most one `*`.
5. After substituting the captured `*`, its candidate path resolves to
   EXACTLY ONE existing workspace file (`.ts`/`.tsx`/`.mts`/`.cts`/`.js`/`.jsx`/`.mjs`/`.cjs`).
   Zero or >1 matches â†’ `None`. Ambiguity is never broken by suffix
   preference: two existing candidates for one alias (`src/owner.mts` and
   `src/owner.cts`) resolve to `None`, and a near-miss suffix that is not a
   routed source extension is not a candidate.

Amendment (#15914): a target that names a directory. When the substituted
target has no source extension, names a directory without a `package.json`, and
the effective module resolution performs directory lookup, the directory's
`index.ts`, `index.tsx`, `index.js` and `index.jsx` join the candidates of
rule 5, under the same exactly-one rule (`x.ts` beside `x/index.ts` resolves
nothing). Directory lookup is taken as performed for `moduleResolution`
`node`, `node10` or `bundler`, and, with no `moduleResolution`, for a `module`
that is absent, `commonjs` or `preserve`. It is not for `node16`, `nodenext`
or `classic`, for another `module` value with no `moduleResolution`, or when
an `extends` base that was not followed could have set `moduleResolution`.
Both options are read through the same `extends` chain as `paths`. A target
written with a source extension names that file only, and a directory with a
`package.json` stays unresolved because its entry fields are not read. Tests:
`crates/ripr/tests/typescript_paths_directory_target.rs`.

Amendment (#4549): the config is read as JSONC, matching `tsc`. `//` and
`/* */` comments and trailing commas before `}` / `]` are removed outside
string literals, then the text is parsed strictly. An unterminated block
comment or string literal, and any other syntax error, still fails closed
with the `ConfigUnparseable` gap; the advice no longer asks for strict JSON.
Line comments end at LF or CR, including CRLF, so each of those config line
endings preserves supported alias and `tsconfig.json` build-output mappings.

### 3. Resolver threading

`Option<&TsAliasMap>` is threaded through:
- `normalized_relative_import_module` â€” for non-relative specifiers, consults
  alias map before returning `None`; on success substitutes the resolved
  workspace-relative path into the existing relative-resolution pipeline.
- `ReExportIndex::build` and `ReExportIndex::resolve_to_owner` â€” so re-export
  chains also benefit from alias resolution.
- All downstream callers: `import_source_matches_owner`,
  `owner_name_shadowed_by_unrelated_import`, `owner_call_relation`,
  `find_related_tests`, `related_test_candidates`, `classify_change`.
- Alias map is built once at the `analyze_diff` call site and passed as
  `Option<&TsAliasMap>` (None when flag OFF).

Amendment (#12754): the root loader still reads only the workspace-root
configs, but an importer whose nearest `tsconfig.json` / `jsconfig.json`
(bounded upward walk from the importing file, cached per run) is not the root
config and owns `compilerOptions.paths` resolves through THAT config's own map,
never the root map. A config owns `paths` when it declares them, inherits them
through a relative in-root `extends` chain, or cannot be read or parsed. The
package map follows the same rules as the root map (single-`*`, one candidate,
unique file, never above the workspace root or absolute), anchors `baseUrl` at the directory of the config that declares it (#11204),
and shares the workspace-package table. It fails closed (unresolved, with the
existing `typescript_path_alias_unresolved` disclosure, whose cause names the package config) when the config uses a `references` or `extends`
form the loader cannot follow, is unreadable or invalid, or when `tsconfig.json` and
`jsconfig.json` in one directory both own `paths`; a specifier that neither the root map
nor the unusable package config's own `paths` keys claim (a workspace package
name) still falls through to workspace packages then. A package with no owning
config keeps the root fallback, and so does an `extends`-only config whose chain
declares no followable `paths`. A package directory is not a full compilation
unit: `include`/`files`, named configs such as `tsconfig.spec.json`, and
`references` are not modeled, and the extraction-gap scoping in `gap_reach.rs`
stays conservative for directories holding a package config.

### 4. Always-on honesty disclosure

Regardless of the `resolve_tsconfig_paths` flag,
`alias_gap_for_unresolved_import` fires whenever a test has a
non-relative, name-matched import that was NOT credited as an owner relation.
The limitation `typescript_path_alias_unresolved` is emitted as additive
evidence on the finding and is CLASSIFICATION-NEUTRAL (does not flip
`no_static_path` to `exposed`). It explains to the user that an aliased
import plausibly targets the owner but could not be resolved.

Amendment (#4550): when the finding has no related test, the disclosure also
replaces the generic "No test references `owner(`" missing summary and next
step. Both name the importing test, the specifier, and the limitation's own
typed cause and recovery hint.

Amendment (#16971): when the finding has no related test **and** the disclosure
names a name-matched owner import (`typescript_path_alias_unresolved`), the
finding reads `static_unknown` rather than `no_static_path`. Third-party
imports that do not name-match the owner (for example `lodash` vs owner
`applyDiscount`) keep `no_static_path` with no disclosure.

Scope: name-matched non-relative imports only. Third-party imports (e.g.
`lodash`, `react`) whose imported symbol name does NOT match the owner's
exported name do NOT trigger the disclosure.

## Acceptance Criteria

### AC-1 (POSITIVE, flag ON)

Given:
- `tsconfig.json` with `baseUrl="."` and `paths={"@/*":["src/*"]}`.
- `src/owner.ts` exists on disk.
- A test at `src/owner.test.ts` that imports `applyDiscount` from `@/owner`
  with a strong `toBe(90)` assertion.
- `resolve_tsconfig_paths = true`.

When `classify_change` is called for a changed line in `src/owner.ts`:

Then: `finding.class == Exposed`, `related_tests.len() == 1`,
NO `typescript_path_alias_unresolved` limitation in evidence.

### AC-2 (EXPLICIT-FALSE CONTROL)

Identical setup, `resolve_tsconfig_paths = false` (explicit opt-out; originally the omitted default):

Then: `finding.class == StaticUnknown`, `related_tests.is_empty()`,
AND `typescript_limitation: typescript_path_alias_unresolved` IS present
in `finding.evidence`.

### AC-3 (AMBIGUOUS FAIL-CLOSED, flag ON)

Given:
- `tsconfig.json` with `paths={"@/*":["gen/*","src/*"]}` (fallback list).
- `gen/owner/` exists as a directory (`tsc` may resolve an index there) and `src/owner.ts` exists.
- Test imports owner from `@/owner`.
- `resolve_tsconfig_paths = true`.

Then: the fallback walk stops at the first target it cannot rule out; the key stays a blocker â†’ resolution returns `None` â†’
`finding.class == StaticUnknown`, AND
`typescript_limitation: typescript_path_alias_unresolved` IS emitted.

### AC-4 (NON-MATCH NEGATIVE)

Given:
- Test imports `cloneDeep` from `lodash` (non-relative, does NOT match
  owner name `applyDiscount`).
- No `resolve_tsconfig_paths` flag.

Then: NO `typescript_path_alias_unresolved` limitation is emitted.

### AC-5 (ALIAS PRECEDENCE AND WRONG-OWNER CONTROL)

An exact key wins over wildcard keys. Otherwise select the matching key with
the longest prefix before `*`, independently of hash-map iteration order.
Selection happens before checking the target's existence or supported shape:
a missing, ambiguous, or unsupported winning target returns `None` rather
than falling back to a broader key.

Equal longest-prefix matches remain unresolved because the loader does not
retain declaration order. A unique longer match still wins over ties among
shorter prefixes. The suffix must match before a key competes on prefix length.

With `"@/*": ["fallback/*"]` and `"@/feature/*": ["src/*"]`, an import of
`@/feature/cart` resolves to `src/cart.ts`, not `fallback/feature/cart.ts`.
A test must not be credited to a same-named owner in the fallback file, through
either a direct alias import or a single-hop barrel re-export. When the winning
key is unsupported, neither owner gains a relation from that import.

This is a bounded preview resolver, not full TypeScript module resolution.
The longest-prefix rule follows the TypeScript
[module reference](https://www.typescriptlang.org/docs/handbook/modules/reference.html#wildcard-substitutions).

## Behavior

### Alias resolution scope

Resolution is file-only: `load_alias_map` reads
`compilerOptions.baseUrl` (optional, #12760) and `compilerOptions.paths` from the first of
`tsconfig.json` / `jsconfig.json` found at the workspace root, merged
over its `extends` chain under the limits above. It does
follow `references` only to same-directory project configs (solution-style amendment above); per-package configs are resolved per importer as described in the #12754 amendment above.

### Resolution decision tree

```
specifier starts with "./" or "../"  â†’  existing relative resolver (no change)
alias_map is None (flag OFF)         â†’  None (fail-closed, no guessing)
alias_map is Some:
  specifier matches a literal key    â†’  select it, including a blocked key
  otherwise matching glob keys      â†’  select unique longest prefix
  longest-prefix tie / no match      â†’  None
selected key:
  empty template list               â†’  None (no broader-key fallback)
  each template in order:
    unsupported template            â†’  None (no later template)
    unique_file_for finds 1 file    â†’  Some, unless extensionless with a
                                       later template under node16/nodenext
    no later template               â†’  None
    candidate not provably absent   â†’  None (the walk stops here)
    provably absent                 â†’  next template
unique_file_for (names read from the directory listing):
  candidate listed in another case   â†’  None
  0 files found                      â†’  None
  1 file found                       â†’  Some(workspace-relative path)
  2+ files found                     â†’  None (ambiguous, fail-closed)
```

Relative-resolver amendment (#4546): the bare specifiers `.` and `..`
(`require('..')`, `import x from '.'`) are relative, like `./` and `../`.
With a known workspace root, an extensionless relative specifier whose
in-root join names a real directory with no sibling file module
(`<path>.{ts,tsx,mts,cts,js,jsx,mjs,cjs}`) resolves to that directory's
`package.json` `main` (a string, in-root, resolving to a supported file or
a directory index) when the manifest exists, else to `<dir>/index`. An
unreadable or invalid manifest, a non-string, absolute, root-escaping or
unresolvable `main`, a symlink, or a join that escaped the root keeps the
lexical module (fail-closed). The alias branch is unchanged. The workspace
root itself may be opened through a symlink (#23579).

Node's lookup order amendment (#22594): `.`, `..` and a specifier that ends in
`/`, `/.` or `/..` name the directory also beside a file module of the same
name, so they never relate a test to that file. A file named exactly like the
extensionless specifier (`lib/parse` beside `lib/parse.js`) is what such a
specifier loads, so it does not relate a test to `lib/parse.js` either, unless
it names `/parse` itself (`require('./parse.js')`): it may then hand that file's
exports on, and the relation stays.

Own-package build entry (#15342): when a relative directory import names the
importer's own package and its JavaScript `main` names unindexed build output,
the adapter can attribute the import to the manifest's single `source` or a
unique indexed `src/` counterpart with the same build stem. Both the source
and manifest must be tracked. A declared filename with an extension must
match as written. A competing module, package directory index,
or root export, an ambiguous source, and a source owned by a nested package
withhold the relation. For a nested package the adapter checks sibling files
as well as directory indexes. It withholds for `.js`, `.jsx`, `.mjs`, `.cjs`,
`.ts`, `.tsx`, `.mts`, `.cts`, `.json` and `.node`, including symlinks.
That set covers TypeScript runners as well as Node's CommonJS lookup.
An uncredited name-matched import reports the unread build entry. When the
tracked source is known, the diagnostic names it and explains that the test
could not be attributed to it. An explicit file import retains its file
identity. This is static source attribution. The
bundle's contents and the test runner's loaded code remain unverified.

This fallback covers non-namespace imports and JavaScript outputs in a
recognized build directory. A root-level bundle or a direct call through a
CommonJS namespace binding gets no build-source link. A test file with mock
declarations is excluded even when the mock names a different dependency.
Stronger related-test candidates take precedence over this fallback. A dirty
snapshot input beside the manifest can also withhold it during committed
analysis.

Build-output amendment (#4551): with a known workspace root, a relative
import whose in-root join lies under the root `tsconfig.json`'s own
`compilerOptions.outDir`, and for which nothing (file, directory or symlink)
exists at the join and no file module exists for it, maps back through the
`tsc` emit layout: the `outDir` prefix is replaced by the root file's own
`rootDir` and the emitted extension by its
source extension (`.js` â†’ `.ts`/`.tsx`, `.jsx` â†’ `.tsx`, `.mjs` â†’ `.mts`,
`.cjs` â†’ `.cts`, extensionless â†’ `.ts`/`.tsx`). It is accepted only when
exactly one such source file exists. The config is read once per run as
JSONC; `extends` is not followed, but the root file's own `outDir`/`rootDir`
override any extended value, so they are read even when `extends` is
present. Without an own `rootDir` the next amendment applies. A built tree (a real emitted file at
the import) also disables the mapping for that import, unless every entry at
the join is a regular file the repository both ignores and does not track
(#17559): that is build output nobody committed, so it reads as absent. The
ignore state is read once per run from one `git status --ignored=matching`
and one `ls-files` call; a force-added file inside an ignored directory is
tracked and still wins, and when the repository cannot answer (no
repository, the tool unavailable) the emitted file still wins. The package
build-entry relation applies the same rule to an emitted `main` under a
build directory the workspace walk indexes (`lib/`, `out/`). An absent,
unreadable or unparseable config, an absent `outDir` or `rootDir`, an
absolute, root-escaping or root-identical `outDir`, an absolute or
root-escaping `rootDir`, a real emitted file, or a missing or ambiguous
source keeps the lexical module. This is independent of
`resolve_tsconfig_paths`, which governs non-relative aliases only.

Build-output layouts amendment (#21707): the mapping also covers these
layouts, under the same rule that nothing the repository keeps exists at the
join. An ignored `dist/x/index.js` reads as absent too. An extensionless import
names a file or a directory's `index`, and is not tied when both have a source.

- `outDir` with no `rootDir`. The directory `tsc` then uses depends on its
  version and on every input, imported files included, so it is not guessed.
  It always contains every input, so it is the common directory of the files
  that `include` and `files` surely select, or an ancestor of it. The import
  is tied to a source only when exactly one of those directories holds a file
  that could emit it (JavaScript files count when `allowJs` is on or could be
  inherited). A file that `exclude` may name is not a sure input; leaving one
  out only adds candidates. An input can import a file above the package, so
  the ancestors go up to the workspace root; `composite` leaves only the
  package directory. No mapping is made when an `include` or `exclude` could
  come from a base config, when a local base sets `rootDir` or another option
  that decides where output goes, or when no input is certain.
- tshy (`package.json` has a `tshy` object). `dist/esm/<p>` and
  `dist/commonjs/<p>`, each optionally below a configured dialect directory,
  come from `src/<p>`. An import whose source has an override for that build
  (`<p>-cjs.cts`, `<p>-<dialect>.ts`) is not tied.
- With `rootDir` set as before, except that no mapping is made when the build
  runs a known bundler and never `tsc` on this config.
- No `tsc` layout is used under `noEmit`, `emitDeclarationOnly` or `outFile`,
  also from a local base, unless a script passes `--noEmit false`.
- Two project files that a package compiles and that state the same `rootDir`
  and `outDir` write one file from one source, so they count as one (#23585).
  With another `rootDir`, or with none stated, they are two builds.
- Who wrote the file. The config says where `tsc` writes, not what else does,
  so the first two layouts, and a `rootDir` below the workspace root, also need
  the package's own scripts to agree: a build or test script runs `tsc` on this
  config (or the package has a `tshy` object), and no other command can write
  the imported file. Build scripts are `build*`, `compile`, `prepare`,
  `prepack`, `pretest` and the like, with their `pre`/`post` scripts and every
  script they run by name, read with the arguments passed on to it. In them a
  command ripr does not know, a script file included, can write anywhere, and
  so can a `tsc` given `--rootDir` or `--allowJs`. A bundler, a copy, a redirect
  or a `tsc` on another config counts where its options say it writes, or
  anywhere when they do not. A script nothing runs counts only when its text
  names the place, or it runs a library bundler or a file that calls a bundler
  with an output path. A development server (`vite`) writes nothing.
- A package below the workspace root is read through its own `tsconfig.json`
  and `package.json`, also below a directory only named like build output.

A build a module re-exports is tied anew in every run, never kept with the
module's cached facts.

A source that shares its path without the extension with another file is not
tied without `rootDir` or under tshy, because a module is identified that way.

When a test file, or a module it imports directly, loads build output that is
not tied to a source file, a `no_static_path` finding of the same package names
the test, the import, the cause and the fix. The class does not change. The
cause replaces the ordinary next step when the test imports the changed name
from that output or at least half of the package's test files load such output;
otherwise it is added to the missing summary. A path put together from string
literals (`require("" + "..")`) is reported this way and is never followed.
Type-only imports, comments and strings are not loads.

No verify command is offered for a test that loads build output, tied or not:
run alone it checks the last build, not the source as edited. The finding says
to rebuild first.

### Disclosure limitation scope

`typescript_path_alias_unresolved` fires on the FIRST uncredited test
that has at least one non-relative import whose `imported` symbol name
matches the owner's exported name. At most ONE disclosure per finding.
It does NOT fire for:
- Third-party imports (`lodash`, `react`) where the imported name does not
  match the owner.
- Namespace imports (`import * as X from '...'`) which do not pinpoint a
  single exported name.
- Tests that were already credited as ownerâ†”test links.

## Required Evidence

Unit tests in `crates/ripr/src/analysis/language/typescript/tests.rs`:

1. `tsconfig_alias_resolution_flag_on_credits_test_as_exposed` â€” POSITIVE
   (AC-1): tsconfig with single-`*` alias, unique file on disk, flag ON â†’
   `class: exposed`, 1 related test, NO alias limitation.

2. `tsconfig_alias_resolution_flag_off_reads_static_unknown_with_disclosure`
   â€” EXPLICIT-FALSE CONTROL (AC-2): identical setup, no alias map â†’ `class:
   static_unknown`, `typescript_path_alias_unresolved` present in evidence.

3. `tsconfig_alias_resolution_multi_entry_value_fails_closed` â€” AMBIGUOUS
   FAIL-CLOSED (AC-3): fallback list whose first target cannot be ruled out, flag ON â†’ alias blocked
   without falling back to a broader key â†’ `class: static_unknown`, disclosure present.

4. `tsconfig_alias_non_owner_import_emits_no_limitation` â€” NON-MATCH
   NEGATIVE (AC-4): third-party import `lodash/cloneDeep`, name mismatch â†’
   NO `typescript_path_alias_unresolved` emitted.

Alias-precedence controls (AC-5) in
`crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs`
exercise all storage permutations of the two/three-key cases, exact-key
priority, unsupported winning keys, missing/ambiguous targets, equal-prefix
ties, lower-prefix ties, suffix matching, and direct/barrel wrong-owner
attribution. Fixture creation is checked, and the consumer control requires
nonempty extracted owners and tests.

## Non-Goals

- Following `references` beyond same-directory project configs one level deep, package-name (`node_modules`) `extends` bases, or bases outside the workspace root or behind a symlink. Relative in-root bases, including cross-directory ones, are followed (#11204).
- Full TypeScript project-graph or compilation-unit resolution (`include`/`files`, named configs such as `tsconfig.spec.json`, `references` membership). The per-importer nearest package config of the #12754 amendment is in scope.
- Node.js module resolution (bare specifier without paths alias).
- Dynamic or computed paths keys.
- `baseUrl`-only resolution without a `paths` entry (would require full node
  resolution semantics).
- Bumping the schema version for this additive evidence field.

## Files Changed

| File | Change |
|------|--------|
| `crates/ripr/src/config.rs` | `RawTypescriptConfig`; `typescript` field in `RawConfig` |
| `crates/ripr/src/config/model.rs` | `TypescriptConfig` struct + accessor |
| `crates/ripr/src/analysis/mod.rs` | `resolve_tsconfig_paths: bool` field in `AnalysisOptions` |
| `crates/ripr/src/app/check/options_builder.rs` | Wire config â†’ `AnalysisOptions` |
| `crates/ripr/src/analysis/language/typescript/tsconfig.rs` | NEW: alias loader |
| `crates/ripr/src/analysis/language/typescript/related_tests.rs` | Thread `Option<&TsAliasMap>` |
| `crates/ripr/src/analysis/language/typescript/classifier.rs` | Thread alias map; collect alias limitations |
| `crates/ripr/src/analysis/language/typescript/static_limit.rs` | `alias_gap_for_unresolved_import` |
| `crates/ripr/src/analysis/language/typescript/mod.rs` | Build alias map; register tsconfig module |
| `crates/ripr/src/analysis/language/typescript/tests.rs` | AC-1 through AC-4 tests |

## Acceptance Examples

### Before (alias import silently dropped)

```
tsconfig:  {"compilerOptions":{"baseUrl":".","paths":{"@/*":["src/*"]}}}
test:      import { applyDiscount } from '@/owner';
           expect(applyDiscount(100, 10)).toBe(90);
result:    class: no_static_path  â† alias not resolved, test dropped silently
```

### After (flag ON, alias resolved)

```
resolve_tsconfig_paths = true
result:    class: exposed
           related_tests: ["applyDiscount returns correct value"]
           NO typescript_path_alias_unresolved limitation
```

### After (`resolve_tsconfig_paths = false`, disclosure emitted)

```
resolve_tsconfig_paths = false  (explicit opt-out)
result:    class: static_unknown
           evidence includes: typescript_limitation: typescript_path_alias_unresolved
```

### Control (third-party import â€” no disclosure)

```
test:      import { cloneDeep } from 'lodash';  // "cloneDeep" != owner "applyDiscount"
result:    NO typescript_path_alias_unresolved limitation emitted
```

## Test Mapping

- `crates/ripr/src/analysis/language/typescript/tests.rs::tests::tsconfig_alias_resolution_flag_on_credits_test_as_exposed`
- `crates/ripr/src/analysis/language/typescript/tests.rs::tests::tsconfig_alias_resolution_flag_off_reads_static_unknown_with_disclosure`
- `crates/ripr/src/analysis/language/typescript/tests.rs::tests::tsconfig_alias_resolution_multi_entry_value_fails_closed`
- `crates/ripr/src/analysis/language/typescript/tests.rs::tests::tsconfig_alias_non_owner_import_emits_no_limitation`

- `crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs::longest_prefix_wins_independently_of_storage_order`
- `crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs::exact_key_wins_over_matching_globs`
- `crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs::unsupported_winning_keys_block_broader_aliases`
- `crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs::unresolved_winner_does_not_fall_back_to_an_existing_broader_target`
- `crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs::equal_longest_prefixes_remain_unresolved`
- `crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs::lower_prefix_ties_do_not_block_a_unique_longer_prefix`
- `crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs::suffix_must_match_before_prefix_precedence_applies`
- `crates/ripr/src/analysis/language/typescript/tsconfig/precedence_tests.rs::direct_and_barrel_relations_do_not_borrow_a_same_named_fallback_owner`

- `crates/ripr/src/analysis/language/typescript/tsconfig/tests.rs::jsonc_tsconfig_with_comments_and_trailing_commas_resolves`
- `crates/ripr/src/analysis/language/typescript/tsconfig/tests.rs::jsonc_line_comment_endings_preserve_alias_resolution`
- `crates/ripr/src/analysis/language/typescript/tsconfig/out_dir_tests.rs::jsonc_line_comment_endings_preserve_out_dir_resolution`
- `crates/ripr/src/analysis/language/typescript/tsconfig/tests.rs::unterminated_block_comment_fails_closed_as_unparseable`
- `crates/ripr/src/analysis/language/typescript/tsconfig/tests.rs::nested_config_template_climbing_to_a_sibling_directory_resolves`
- `crates/ripr/tests/typescript_tsconfig_alias_default.rs::nested_config_template_with_parent_segment_relates_the_test`

Amendment (#18080): a `#` subpath import resolves through the `imports`
field of the importer's NEAREST `package.json`, as Node and `tsc`
(`node16`/`nodenext`/`bundler`) do. An exact `#` key wins, else the
single-`*` pattern key Node's `patternKeyCompare` ranks first (longest
prefix, then longest key; the capture must be non-empty), the same order
workspace `exports` keys now use; every string target under any condition
is a candidate, a `null` under any condition leaves the key unresolved, a `.js`/`.mjs`/`.cjs` target also names its
`.ts`/`.tsx`/`.mts`/`.cts` source, and the candidates must name exactly one
indexed workspace source (build output mirrors to `src/` as for `exports`).
A target that is not `./`-relative (another package), a `null` target, an
ambiguous candidate set, and a nearer manifest without `imports` (Node
never consults an outer one) leave the specifier unresolved. A `paths` key
of the importer's governing config that claims the specifier keeps
precedence. Tests: `crates/ripr/tests/typescript_subpath_imports.rs`.
The capture fills every `*` of a target, as Node does (#19042).

## Implementation Mapping

- `crates/ripr/src/analysis/language/typescript/tsconfig.rs` â€” `TsAliasMap`, `load_alias_map`, `parse_alias_map`, `GlobEntry`, `TsAliasMap::resolve`, `TsAliasMap::unique_file_for`
- `crates/ripr/src/analysis/language/typescript/related_tests.rs` â€” `normalized_relative_import_module` (non-relative arm), all downstream callers threaded with `alias_map`
- `crates/ripr/src/analysis/language/typescript/workspace_packages.rs` (`WorkspacePackages::resolve_subpath_import`, `package.json` `imports`) and the `#` subpath branch of `normalized_relative_import_module`
- `crates/ripr/src/analysis/language/typescript/static_limit.rs` â€” `alias_gap_for_unresolved_import`
- `crates/ripr/src/analysis/language/typescript/classifier.rs` â€” `classify_change` alias limitation collection; `#[allow(clippy::too_many_arguments)]`
- `crates/ripr/src/analysis/language/typescript/mod.rs` â€” alias map construction in `analyze_diff`
- `crates/ripr/src/config.rs` + `crates/ripr/src/config/model.rs` â€” `RawTypescriptConfig`, `TypescriptConfig`
- `crates/ripr/src/analysis/mod.rs` â€” `resolve_tsconfig_paths: bool` in `AnalysisOptions`

## Which Import The Disclosure Names

When several tests import the owner's name
through specifiers ripr cannot resolve, the `typescript_path_alias_unresolved`
disclosure names one whose specifier ends in the owner's file name or one of
its folders (`lib/ui-solid-dom` for `src/ui-solid-dom/Table.tsx`), before a
sibling entry point that exports the same name (#23012).

## Later Amendment

RIPR-SPEC-0243 (2026-10-04) records the workspace package resolution of
#4554 in the TypeScript reach chain. A non-relative specifier that names
an in-workspace package's `package.json` `name` resolves through that
manifest to exactly one indexed workspace source, after `paths` and
whether or not `resolve_tsconfig_paths` is on. A shared or unresolved
name fails closed.

Unrelated package amendment (#22910): the `typescript_path_alias_unresolved`
disclosure names an import of a workspace package only when that package
holds the changed file or depends on the package that does, directly or
through other workspace packages, by any dependency field, also one that installs
it under another name (`npm:@acme/ui@1`, `link:../ui`). A shared name or a
file below no named package counts as related.

Nested-template parent amendment (#18068): a `paths` template's own `..`
segments are applied lexically after the template is joined onto its anchor
(the declaring config's directory and `baseUrl`), as `tsc` does, so a nested
`tests/tsconfig.json` mapping `"pkg": ["../src/mod.ts"]` names `src/mod.ts`.
The candidate fails closed before any filesystem probe when the joined path
climbs above the workspace root or carries a rooted or prefix component, and
a `..` segment captured from the importer's specifier by a `*` is never
applied.

Bundle amendment (#22911): when no target of an entry and no `src/`
counterpart of one is an indexed source, and every runtime target is a file
directly in build folders whose name is the package's name (with or without its
scope), the words of the subpath, and then only format or mode words (`cjs`,
`esm`, `umd`, `production`, `min`), the package's one `src/index` source is the
entry, or `src/<subpath>` for a subpath. A bundle with another name, a second
target with another name and two such sources fail closed. A build
target below `dist/src/` has its counterpart in `src/`.

## Metrics

- `tsconfig_alias_flag_on_exposed` â€” flag ON + unique resolution â†’ `exposed` (AC-1)
- `tsconfig_alias_flag_off_disclosure` â€” flag OFF â†’ `static_unknown` + disclosure limitation (AC-2)
- `tsconfig_alias_multi_entry_fail_closed` â€” multi-entry value â†’ fail-closed + `static_unknown` + disclosure (AC-3)
- `tsconfig_alias_non_owner_no_disclosure` â€” third-party import â†’ no disclosure (AC-4)
