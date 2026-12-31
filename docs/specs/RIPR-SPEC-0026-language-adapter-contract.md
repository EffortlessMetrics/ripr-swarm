# RIPR-SPEC-0026: Language Adapter Contract

Status: accepted

## Problem

`ripr` is single-language by accident. The analyzer, output schema, LSP,
agent, generated CI, gate, baseline, ledger, proof, front-panel,
packet-index, and inline-comment surfaces all assume Rust source files and
Rust tests, even though the domain types, output renderers, and Lane 4
report producers are already language-neutral.

Mixed-language repositories want the same evidence surface across Rust,
TypeScript/JavaScript, and Python. Adding a second language without an
explicit boundary would multiply single-language assumptions across every
internal module and would tempt RIPR into per-language schema forks,
per-language CLIs, or a workspace split.

This spec defines the language-neutral adapter boundary, the language
router, the additive optional output metadata, the repo-config opt-in, and
the preview posture. Per-language behavior contracts live in separate
specs:

- [RIPR-SPEC-0027: TypeScript preview static facts](RIPR-SPEC-0027-typescript-preview-static-facts.md)
- [RIPR-SPEC-0028: Python preview static facts](RIPR-SPEC-0028-python-preview-static-facts.md)
- [RIPR-SPEC-0391: Ruby preview static facts](RIPR-SPEC-0391-ruby-preview-static-facts.md) (proposed contract; no adapter yet)
- [RIPR-SPEC-0414: Go preview static facts](RIPR-SPEC-0414-go-preview-static-facts.md) (proposed contract; no adapter yet)
- [RIPR-SPEC-0405: Julia preview package, dispatch, Test, numerical, array, and native boundaries](RIPR-SPEC-0405-julia-preview-package-dispatch-test-numerical-array-native-boundaries.md) (proposed contract; no adapter yet)

The proposal context is in
[RIPR-PROP-0001: Multi-Language Adapter Preview](../proposals/RIPR-PROP-0001-multi-language-adapter-preview.md).

## Behavior

The canonical flow is:

```text
diff
-> language router (file path + repo config)
-> per-language LanguageAdapter
   -> source facts (owners, tests, assertions)
   -> probes (changed owners x changed lines)
   -> classification (existing exposure classes)
-> domain RIPR evidence (language-neutral)
-> existing output, LSP, agent, CI, gate, ledger, proof, front-panel,
   packet-index, and review-comments surfaces
```

The router is pure path classification plus repo configuration. Adapters
do the language work. The domain stays language-neutral so every existing
report can carry preview-language findings without a schema fork.

Rust remains the reference adapter and the only adapter that may be
`stable` or higher under the existing capability vocabulary. TypeScript
and Python adapters are `alpha` and explicitly `preview` until per-language
specs and fixtures justify a higher status.

## Inputs

| Input | Required? | Purpose |
| --- | --- | --- |
| Workspace root | yes | Same root the existing CLI/LSP receives. |
| Diff (paths + spans) | yes | Same diff inputs as the Rust path. |
| Source file content | yes | Read through the existing file abstraction. |
| Repo configuration | yes | `ripr.toml` declares which languages are enabled when present. |
| Project detection | yes | A missing `ripr.toml` may enable a preview adapter only when a language-specific detector recognizes the repository shape. |
| Cargo feature set | yes | Determines which preview adapters are available in the current binary. |
| Language router decision | yes | Maps each changed file to at most one adapter. |
| Existing report inputs | optional | Lane 4 producers continue to consume their existing artifacts; language metadata is additive. |

The boundary does not consume a runtime typechecker, build graph from a
language toolchain, mutation runner output, provider context, or live
editor buffers (the saved-workspace boundary is unchanged).

## Outputs

The adapter boundary contributes additive optional fields to existing
output schemas. No schema version is incremented; no per-language schema
fork is permitted.

Additive optional fields:

- `language`: one of `rust`, `typescript`, `javascript`, `python`, `perl`
  for adapters that exist today. `julia` and `go` are future values reserved
  by their proposed per-language specs (RIPR-SPEC-0405, RIPR-SPEC-0414);
  no adapter emits them yet, and `languages.enabled` rejects them as
  unknown until the corresponding adapter lands. Omitted when unknown.
- `language_status`: `stable` or `preview`. Omitted when `rust`.
- `probe.owner`: stable owner identifier when a preview adapter can map the
  changed line to an owner. Per-language specs define the identifier shape.
- `owner_kind`: bounded vocabulary (`function`, `method`, `class_method`,
  `arrow_function`, `component`, `module_function`); omitted when unknown.
- `static_limit_kind`: bounded vocabulary describing why a probe could not
  be classified (`dynamic_dispatch`, `metaprogramming`,
  `missing_import_graph`, `decorator_indirection`, `mocked_module`,
  `opaque_custom_assertion_helper`, `property_based_test`,
  `unresolved_pytest_fixture`, `unsupported_syntax`,
  `cross_language_oracle_visibility_unresolved`,
  `rust_transitive_reach_unresolved`,
  `rust_integration_public_api_path_unresolved`,
  `rust_macro_reach_unresolved`,
  `python_transitive_reach_unresolved`). The complete wire vocabulary is in
  [Output Schema](../OUTPUT_SCHEMA.md#enums). [RIPR-SPEC-0414](RIPR-SPEC-0414-go-preview-static-facts.md#limitation-vocabulary)
  defines the Go stop conditions and their boundaries with shared kinds.
- `confidence_basis` (list of `{code, summary}`) and `confidence_why_capped`
  (one line): why a preview finding's per-class constant `confidence` is
  capped (#10700). Omitted when empty, which is always the case for Rust.
  The stable codes start with `preview_stages_not_modeled` followed by
  `syntax_first_no_type_resolution`. When a direct comparison establishes
  both intermediate stages (RIPR-SPEC-0243), only the syntax cap applies.
  At most one additional evidence reason follows, in order of precedence.
  The choices are `discriminator_not_established`
  (`static_unknown`), `infection_not_established` (`infection_unknown`),
  `propagation_not_established` (`propagation_unknown`), `no_related_test`, `oracle_below_strong` (no strong
  oracle, including for `exposed`), `boundary_input_not_matched`,
  `boundary_input_not_established` (a strong Python test reaches the owner
  but its input cannot be placed against a computed or unbound operand, or
  the changed predicate contains multiple order comparisons whose boundary
  the reader cannot isolate), or
  `observation_not_confirmed`. The basis explains the score only: it never
  changes the score, the class, actionability or repair-packet readiness, and
  a preview score is not on the same scale as Rust's `confidence`.

Reports gaining these fields:

- `check.json` finding entries
- repo-exposure seam entries
- agent seam packets
- PR guidance comments
- PR evidence ledger entries
- assistant-loop proof entries
- first-useful-action entries
- pr-review front-panel routes
- report packet index entries (group label only)

Generated CI summaries may group advisory output by language when
`[languages]` declares more than Rust. Default summary output remains
Rust-only when only Rust is enabled.

## Language Router

Routing rules:

- `*.rs` → Rust adapter (always).
- `*.ts`, `*.tsx`, `*.mts`, `*.cts` → TypeScript adapter (preview; auto-enabled by
  project detection when no `languages.enabled` list is configured).
- `*.js`, `*.jsx`, `*.mjs`, `*.cjs` → TypeScript-family adapter with
  JavaScript preview labels (preview; auto-enabled by project detection when no
  `languages.enabled` list is configured).
- `*.py` → Python adapter (preview; auto-enabled by project detection when no
  `languages.enabled` list is configured and the binary includes `lang-python`).
- Future, not yet routed: `*.jl` will route to a Julia adapter (preview,
  opt-in) once that adapter lands with a `lang-julia` feature (see
  RIPR-SPEC-0405). Until then `.jl` stays an unanalyzed source language
  with a typed limitation, and `languages.enabled` rejects `julia`.
- Future, not yet routed: `*.go` will route to a Go adapter (preview,
  opt-in) once that adapter lands with a `lang-go` feature; `*_test.go`
  will be test source (see RIPR-SPEC-0414). Until the adapter lands `.go`
  stays an unanalyzed source language with a typed limitation, and
  `languages.enabled` rejects `go`.
- Perl fact-packet preview is a producer/consumer path, not a live Perl parser
  route in this contract slice. A configured Perl language value must fail
  closed unless the binary was built with `lang-perl`, and `ripr check` must not
  launch `perl-lsp` or inspect live Perl package/runtime state by default.
- Files matched by no adapter pass through unchanged (no probes, not an
  error).

Repo configuration adds a `[languages]` section to `ripr.toml`:

```toml
[languages]
enabled = ["rust"]
# Preview adapters are opt-in. Adding "typescript", "python", or "perl" enables
# the corresponding preview surface when the binary supports it. "julia" and
# "go" are rejected as unknown until their adapters land.
```

The default `enabled` value is `["rust"]`. Preview adapters do not run
when absent from explicit `enabled`. When no `enabled` list is configured
(no `ripr.toml`, or a `ripr.toml` that tunes only other settings), a
language-specific project detector may add a preview adapter for a recognized
project root. Python project detection is the first such exception; it also
selects Python when Python packages sit below the root (RIPR-SPEC-0082, #20828,
#22769);
TypeScript project detection follows it, selecting the TypeScript adapter
from a root project marker in `TYPESCRIPT_PROJECT_MARKERS`
(`crates/ripr-contract/src/config/typescript.rs`), or from detectable
TypeScript source (`.ts`, `.tsx`, `.mts`, `.cts`; not generated names,
`.d.ts` declarations or excluded directories) below root `src` or `tests`.
The same test applies to each non-hidden, non-excluded directory one level
below the root and to each child of `packages/`, `apps/`, `libs/` and
`libraries/`; vendored and excluded trees never select it, nor do deeper ones;
below the root, hidden directories are skipped too. `package.json` alone and
tooling config files such as `eslint.config.js` do not select it
(a `jsconfig.json` does mark a JavaScript project). A package-led root does:
a `package.json` with JavaScript or TypeScript source at the root or under
`src/`, `lib/`, `test/`, `tests/`, `__tests__/` or `resources/`, whether or not a Python project marker is also
present (#11336). A `packages/`, `apps/`, `libs/` or `libraries/` child shaped
that way selects it too, which is how a JavaScript-only workspace is selected
(#15914). A running language server reloads the detected languages when one
of these inputs appears or disappears, below the root as well as at it
(#15988): the path rule beside the detector
(`nested_typescript_detection_input`) names the nested inputs, and the
watcher registers globs for them anchored at the workspace root, since a
client may match an unanchored glob against the absolute path. A `Cargo.toml`
appearing or disappearing beside a package-led manifest, and a deleted folder
that could have held these inputs, ask for the same reload. Beside a `Cargo.toml`, only the root and `src/` count, since
Rust `tests/` hold integration tests and fixtures (#11418). A binary built without
`lang-typescript` ignores the detector silently. A
`--languages rust,typescript` CLI flag overrides config when needed.

The same reload runs when a marker file of a nested Python package that turns
Python on (`pyproject.toml`, `setup.py`, `setup.cfg` or `pytest.ini`) appears or
disappears, or when a folder that could have held one is deleted (#22083). It
runs as well for the files that make a folder a Python service (#23620):
`requirements.txt`, `manage.py` and Python source below `src`, `tests` or `test`.
`is_nested_python_detection_input`, beside the detector, names those paths. An
edit to such a file is not a detection input, because only its presence is read.

The VS Code extension uses `tsconfig.json`, `jsconfig.json`, `deno.json`, and
`deno.jsonc` as workspace activation markers. See
[editor activation](../EDITOR_EXTENSION.md#activation).

An explicit `[languages] enabled` list is authoritative; a `ripr.toml` without
one keeps detection. For example, a Python-shaped
repository with `[languages] enabled = ["rust"]` must keep Python preview
disabled.

Runtime opt-in is not the same as build-time availability. The published
default build may include preview adapter support, but Rust-only binaries
are allowed. If `languages.enabled` names a preview language that was not
compiled into the current binary, config validation must fail closed with
an actionable message naming the missing Cargo feature, such as
`lang-typescript`, `lang-python`, `lang-perl`, `lang-julia`, or `lang-go`. The editor and other projection
surfaces must treat that as unavailable adapter state, not as a reason to
invent diagnostics.

That refusal applies to a `ripr.toml` in the analysis root. A `ripr.toml`
discovered in an ancestor directory is repository policy written for the
repository's full build, so a reduced binary that inherits it leaves the
uncompiled preview language out of the effective set instead of refusing
(#16130). Rust is still analyzed. Each uncompiled language that changed
files gets a `language_adapter_unavailable` limitation naming the missing
Cargo feature and a bounded listing of those files, so the analysis is not
complete over them.

The same omission applies to project detection under a `ripr.toml` that has
no `[languages] enabled` list (#17502). When Python project markers are
detected and the binary was built without `lang-python`, Rust is still
analyzed and changed Python files get the same `language_adapter_unavailable`
limitation. With no `ripr.toml` at all, detection still refuses and names the
missing feature.

### Exact handwritten Rust recovery

`[languages.rust] handwritten_files` declares exact normalized repository-relative
`.rs` files that should be analyzed despite conventional generated names or
directories. The default is empty. It does not override explicit generated globs,
generator headers or vendor markers. Diff, worktree and repository consumers
must reuse the generated-source authority and selected config. Inclusion changes
discovery only: an ineffective test must not gain exposure from its filename
being admitted. Skipped-source recovery must name this bounded opt-in and its
precedence, while preserving honest limitations for sources still excluded.

### Generated files of the preview languages

A changed TypeScript, JavaScript or Python file is left out, and named in a
`language_scope_unsupported` limitation, when a comment in its first five lines
says that a generator wrote it: `@generated`, or `generated` with
`DO NOT EDIT` (#17522).

`# Generated by Django` counts only for a file in a `migrations` folder that has
nothing a person wrote (#21454): plain imports, with `migrations` taken from
`django.db`, and one `Migration` class that holds only the assignments Django
writes, each list closed by a bare `]`, whose `operations` are calls on Django's
`migrations` module other than `RunPython`, `RunSQL` and
`SeparateDatabaseAndState`. An import in parentheses ends at its first `)`. A
function, a `lambda`, an operation from another module or any other statement
keeps the file analyzed, because `makemigrations --empty` writes the same header
above hand-written code. When a change removes lines, the file before the change
must pass the same test, so deleting such code keeps its findings.

## Required Evidence

The contract is supported only when the implementation can show:

- `LanguageId`, `LanguageAdapter`, `LanguageFacts`, `OwnerFact`,
  `TestFact`, `AssertionFact`, `RelatedTest`, `FlowSink`, `Probe`, and
  `StaticLimit` are part of the language-neutral domain or analysis
  layer.
- Rust fact extraction sits behind `RustAdapter` with no observable
  fixture, golden, or output schema change.
- Existing Rust fixtures pass `cargo xtask fixtures` and
  `cargo xtask goldens check` with no diff.
- Additive `language` and `language_status` fields appear only when
  populated and roundtrip through JSON serialization.
- The language router has fixture coverage for `.rs`, `.ts`, `.tsx`,
  `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, `.cjs`, `.py`, unmatched
  extensions, and excluded paths. Perl
  fact-packet preview coverage belongs to RIPR-SPEC-0064 until a live Perl
  router is intentionally added.
- `ripr.toml` parses `[languages] enabled` and rejects unsupported
  values with a clear error.
- `ripr.toml` rejects languages whose adapter Cargo feature is unavailable
  in the current binary with a clear error naming the missing feature.
- Generated CI fixtures cover Rust-default behavior (unchanged) and
  language-grouped advisory summaries when more than Rust is enabled.
- `policy/architecture.txt`, `policy/workspace_shape.txt`,
  `policy/public_api.txt`, and `policy/non_rust_allowlist.txt` remain
  satisfied; no new crate, binary, LSP server, or editor extension is
  added.
- Output schema, traceability, capability matrix, and campaign entries
  point to the new behavior.

## Non-Goals

- No runtime mutation execution.
- No blanket default-on preview adapters. Project detection may select a
  preview adapter for a recognized repository root only when explicit
  `ripr.toml` language config is absent.
- No requirement that every distributed binary ships every preview parser
  dependency.
- No new published crate, binary, LSP server, or editor extension.
- No typechecker, build-graph, or runtime tool dependency by default.
- No generated tests.
- No automatic source edits.
- No provider or API calls from the adapter layer.
- No per-language schema fork.
- No parity or adequacy claims for preview languages.
- No reinterpretation of existing exposure vocabulary; preview adapters
  use the same conservative classes and static-limit vocabulary as Rust.
- No change to inline-comment defaults, gate authority, branch protection,
  or `pull_request_target` defaults.

## Acceptance Examples

Rust-only repo, default config:

- Existing Rust fixtures unchanged; `language` and `language_status`
  omitted from all outputs; no preview adapter runs; no CI behavior
  change.

Mixed Rust + TypeScript repo, `[languages] enabled = ["rust", "typescript"]`:

- Rust findings emit `language = "rust"` and continue to drive the front
  panel and gate authority.
- TypeScript findings emit `language = "typescript"`,
  `language_status = "preview"`, and are visible across repo exposure,
  agent packets, PR guidance, evidence ledger, assistant proof, front
  panel, and report packet index.
- Default generated CI groups advisory summaries by language without
  changing pass/fail authority.

Preview disable:

- Removing `typescript` from `[languages] enabled` removes preview
  findings from every report without leaving stale artifacts.

Mixed Rust + preview repo-mode run with a recoverable Rust adapter failure
(#6470):

- The run completes and retains preview-language sibling evidence.
- The failed Rust adapter is recorded as a `Failed` child, not
  `Unavailable`.
- Hard Rust repo refusals (`repo_scope_oversized`,
  `partial_budget_invalid`) still propagate as top-level errors with the
  existing non-consumable refusal envelope.

## Test Mapping

Follow-up fixtures and tests cover:

- Rust fixture/golden regression suite (must remain unchanged).
- Additive optional field roundtrip tests for `language`,
  `language_status`, `owner_kind`, and `static_limit_kind`.
- `confidence_basis` reason selection per class and oracle state, wire
  rendering (empty writes nothing; non-empty is valid escaped JSON), and
  serde skip-when-empty on `Finding`.
- Language router fixtures for `.rs`, `.ts`, `.tsx`, `.mts`, `.cts`,
  `.js`, `.jsx`, `.mjs`, `.cjs`, `.py`, unmatched extensions, and excluded
  paths.
- Repo configuration parsing of `[languages] enabled` including
  unsupported values.
- Repo configuration parsing rejects `perl` with a clear `lang-perl` message
  when the current binary lacks the Perl preview feature.
- Repo configuration parsing rejects `julia` with a clear `lang-julia` message
  when the current binary lacks the Julia preview feature.
- Repo configuration parsing rejects `go` with a clear `lang-go` message when the
  current binary lacks the Go preview feature (planned with RIPR-SPEC-0414; the
  `go` value is rejected as unknown until the scaffold lands).
- Generated CI fixtures for Rust-default and language-grouped advisory
  summaries.
- Rust discovery floor (#8547): under Instant, Draft and Fast a diff with no
  analyzable Rust file and no open index document returns the empty complete
  result without walking the Rust workspace, keeps the generated-file skip
  count and the registered harness identities, and Deep, Ready, open
  documents and real Rust edits still walk.

Per-language tests belong to RIPR-SPEC-0027 and RIPR-SPEC-0028.

## Implementation Mapping

Follow-up implementation belongs to Campaign 27 in
[Implementation campaigns](../IMPLEMENTATION_CAMPAIGNS.md):

- `spec/language-adapter-preview-contract` (this spec set: RIPR-SPEC-0026
  plus RIPR-SPEC-0027 and RIPR-SPEC-0028).
- `analysis/language-adapter-boundary` introduces `LanguageId`,
  `LanguageAdapter`, `LanguageFacts`, and the router behind the existing
  Rust pipeline.
- `analysis/rust-adapter-behind-boundary` moves Rust fact extraction
  behind the adapter trait without changing observable behavior,
  fixtures, or goldens.
- `output/language-metadata` adds the additive optional fields across
  existing reports and updates `docs/OUTPUT_SCHEMA.md`.
- `analysis/typescript-preview-adapter` implements RIPR-SPEC-0027.
- `analysis/python-preview-adapter` implements RIPR-SPEC-0028.
- `lsp/editor-language-routing` extends the VS Code extension language
  selectors without changing Rust saved-workspace defaults.
- `ci/language-aware-grouping` updates generated CI advisory summaries.
- `docs/language-adapter-preview-workflow` documents enabling preview
  adapters, mixed-language reports, preview labels, and static-limit
  guidance.
- `dogfood/language-adapter-preview-receipts` adds checked TypeScript and
  Python preview receipts.
- `campaign/language-adapter-preview-closeout` records the closeout
  audit, preview boundary, and any decisions deferred to a later
  campaign.

No follow-up may change Rust analyzer behavior, recommendation ranking,
gate semantics, LSP/editor behavior for Rust seams, provider behavior,
source files, generated tests, mutation execution, branch protection,
`pull_request_target` defaults, or default CI blocking.

## Metrics

The contract makes these counts available to later metrics surfaces:

- `language_adapter_router_routed_files`
- `language_adapter_router_unmatched_files`
- `language_adapter_languages_enabled`
- `language_adapter_rust_findings`
- `language_adapter_preview_findings_visible`
- `language_adapter_preview_findings_suppressed`
- `language_adapter_static_limit_dynamic_dispatch`
- `language_adapter_static_limit_decorator_indirection`
- `language_adapter_static_limit_missing_import_graph`
- `language_adapter_static_limit_metaprogramming`
- `language_adapter_static_limit_mocked_module`
- `language_adapter_static_limit_opaque_custom_assertion_helper`
- `language_adapter_static_limit_property_based_test`
- `language_adapter_static_limit_unresolved_pytest_fixture`
- `language_adapter_static_limit_unsupported_syntax`
