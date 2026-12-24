# RIPR-SPEC-0108: Evidence-Promotion Honesty Meta-Gate

Status: accepted

Owner: product / swarm

Created: 2026-06-14

Linked issues:

- (none — standing capstone for the fake-clean bug class)

Linked PRs:

- None yet

Support-tier impact:

- Honesty enforcement meta-gate: no classifier behavior change; additive xtask
  report-envelope fields are allowed when documented here; no `ripr check` JSON
  schema bump and no version bump. This spec pins the semantic expectation that
  non-promoted charter fixtures must remain non-promoted, independently of
  whether a golden was re-blessed. Tier labels and claim boundaries remain
  governed by the canonical ledger in
  [support tiers](../status/SUPPORT_TIERS.md).

Policy impact:

- No new crates, binaries, functions, LSP servers, or analyzer behavior changes.
- `check-evidence-promotion-honesty`: reads byte-pinned golden
  `expected/check.json` for each pure charter member and asserts the invariant.
- `check-evidence-promotion-honesty --pinned-external`: executes exact
  real-repo launch points against the current RIPR binary and asserts the same
  semantic product expectations.
- The command writes a typed corpus result envelope at
  `target/ripr/reports/corpus-summary.{json,md}` so infrastructure, budget,
  golden, and semantic failures do not collapse into one generic failure.
- New corpus manifest: `fixtures/evidence-promotion-honesty-corpus/corpus.json`.
- Every corpus case declares a `tier`: `pure` for tiny checked-in fixtures, or
  `pinned_external` for exact-repo cases with repo, command, commit, patch, and
  budget metadata.
- Registered in CI (routed-rust.yml and ci.yml) next to `check-fixture-contracts`.
- `evidence-promotion-honesty-corpus` added to `is_manifest_only_fixture_dir`
  denylist so `goldens check` skips it.
- Does NOT unify per-language matcher functions.
- Does NOT run mutants or re-classify any finding.

## Problem

### The recurring fake-clean bug class

Across multiple PRs (RIPR-SPEC-0094, RIPR-SPEC-0097, RIPR-SPEC-0098,
RIPR-SPEC-0103, RIPR-SPEC-0104, RIPR-SPEC-0106, RIPR-SPEC-0107), the same
failure mode re-appeared: a finding was promoted to `exposed` when its evidence
did not structurally match the seam. Each fix required a new fixture and a
golden to pin the corrected behavior.

### Why `goldens check` alone is not sufficient

`goldens check` asserts `binary == golden` (byte comparison). If a developer
changes the classifier and re-blesses the golden of a known fake-clean fixture
from `weakly_exposed` → `exposed`, `goldens check` passes — binary now matches
the new (dishonest) golden. The semantic expectation that *this fixture must
stay non-promoted* is not enforced by `goldens check`.

### The gap

There was no standing CI gate that read the byte-pinned golden and asserted "no
finding may be `exposed` for charter member X, regardless of what the golden
says it was re-blessed to."

## Whole-wildcard discriminator controls

The six `wildcard_oracle_*` fixtures cross original/wrong return values with
whole wildcard, exact2 and guarded equality assertions. Each actual fast-mode
output retains one return-value finding and one related test. Whole unguarded
wildcards remain relational/weak and must not promote; exact and guarded
controls retain strong discrimination. The independent `score(1) == 2`
contract and native runtime control establish why the wildcard is vacuous.
These synthetic charter members do not alter the selected real-Rust corpus
denominator or establish representative-project accuracy. Golden assertions
pin a nonzero finding count and oracle fields so empty findings cannot pass
even when report-level scope or limitations are retained.
The typed `expected_related_test` assertion also pins the test's file, line,
name and oracle fields on every selected finding, with an optional
`relation_reason` pin for reach-identity cases. Deleting that JSON evidence
cannot pass by retaining top-level oracle fields and human prose.

The `rust_qualified_foreign_receiver` charter member pins one changed local
method and strong oracle rows that call another crate's same-named type,
including a Unicode module alias. Both rows must remain
`weak_token_substring`. The finding is reported as `static_unknown`
(`gap_evidence_unresolved`, from the implicit iterator-call gap); the class pin
only holds the non-promotion, and the `weak_token_substring` relation pins
carry the rejection of the old false reach claim. A second local method
ensures Fast mode enters ambiguous-name matching without depending on foreign
dependency indexing.

Oracle projection validation also accepts the renderer's anchored related-test
sentence (`- related test ... uses weak relational check oracle: ...`, or the
strong exact-value counterpart). The descriptor before the assertion controls
kind and strength; diagnostic text inside the assertion cannot override it.
The separator follows a complete path, line and test identity, so a path that
contains ` uses ` does not hide an otherwise valid oracle projection.

A related-test row whose expected strength is `none` has no kind to project, so
it matches only an expected kind of `unknown` and the absent-oracle phrase
`uses no oracle`, followed by the end of the line, `;`, `:` or `,`. A row whose
expected strength is `unknown` matches only the `not graded against this probe`
phrase. The legacy `none unknown oracle` spelling and `no oracles` prose do not
match (`evidence_promotion_human_oracle_line_accepts_absent_oracle_wording`,
#8747).

## Behavior

### The invariant

> A finding may not be promoted to `exposed` unless its evidence STRUCTURALLY
> matches the seam. Each confirmed fake-clean is a pinned charter member that
> must stay non-promoted.

### The gate (`check-evidence-promotion-honesty`)

1. Loads `fixtures/evidence-promotion-honesty-corpus/corpus.json`. The load
   rejects duplicate object keys (issue #2277): `serde_json`'s last-wins rule
   would silently drop a spliced case's pin while the file still parses, so a
   duplicate key anywhere in the corpus fails the gate closed with a parse
   error naming the repeated key. Cases also load from
   `fixtures/evidence-promotion-honesty-corpus/cases/*.json`, one case object
   per file appended after the `corpus.json` cases in file-name order, so a PR
   adds its case as a file of its own instead of editing the shared `cases`
   tail. A case file without an `id`, or an `id` already present, fails the
   load. Only an absent `cases/` directory is optional: a `cases` path that is
   not a readable directory, or a directory entry that fails to enumerate,
   fails the load instead of leaving a smaller corpus that passes. The three
   consumers (the validator, the summary metadata and pinned-external
   selection) share that one reader.
2. For each pure case, reads exactly one byte-pinned source artifact:
   - `source_fixture` -> the fixture's `expected/check.json` (covered by
     `goldens check`);
   - `source_report` -> a checked-in JSON report artifact for product states
     outside the standard `goldens check` runner, or a narrowly labeled expected
     test projection compared exactly with a real public producer in the required
     suite. A projection carries only the fields judged by its contract and makes
     no captured-output or execution claim. Independent invariant controls must
     reject false-credit and empty-report re-blessing.
     A case that pins a repo seam (`expected_repo_seam_grip` or `expected_repo_seam_related_test`) also names the
     Cargo `report_subject` the report was captured from. The gate regenerates
     that subject with the current binary (`ripr check --mode draft --format
     repo-exposure-json`) and fails when the committed report differs in the
     judged fields: the seam set, each seam's `grip_class` and stage states, and
     each related test's `oracle_strength` and `relation_reason`. A seam's
     per-stage `evidence_path` summaries are judged too, but only for a capture
     recorded at the analyzer's current `CACHE_SCHEMA_VERSION`: a pinned capture
     is not parsed for them, so its pin keeps its tolerance whole. A present but
     malformed `evidence_path` (a non-object value, a non-object stage entry, or
     a non-string `state`, `confidence` or `summary`) is a violation rather than
     an empty read that compares equal on both sides. Producer
     version, timestamps and the root are not judged. A repo-seam case without a
     regenerable subject fails (#12144). A committed capture selected for
     regeneration must carry `source_subject.corpus.cache_schema_version` so
     the gate can decide whether to judge its summaries (#14765).
     Every committed report under `reports/` that carries
     `source_subject.corpus.cache_schema_version` must record the analyzer's
     current `CACHE_SCHEMA_VERSION`, read from `seam_cache.rs`; an older
     generation is allowed only through a `report_cache_schema_pins` entry in
     the corpus naming the report, the version it is held at and a reason. A
     pin that disagrees with the report, is not older than the current version, or names
     no capture fails (#12293).
     The standalone `check-evidence-promotion-honesty --producer-schemas`
     check verifies report digests, generation pins, and producer provenance
     from locally available Git objects (#15533). A capture's
     `analysis_inputs.analyzer_version` must name a full build commit. For a
     clean producer, the module-level Rust constant `CACHE_SCHEMA_VERSION`
     at that commit must match the recorded generation, even for pinned
     captures. A dirty producer requires a valid pin. A missing stamp or
     unavailable clean producer source fails as missing evidence. The required
     honesty gate checks currentness and pins. Producer history verification
     is an explicit opt-in while producer retention is being resolved.
     Every committed full capture (a report carrying the producer's `artifact`
     block or `source_subject.corpus`) must carry an `artifact.content_sha256`
     that matches its own bytes under `raw_json_placeholder_v1` (#12602). A
     capture with no digest fails and names the file, so deleting the field
     does not evade the check; the only way past it is a
     `report_digest_exemptions` entry in the corpus naming the report and a
     reason. An exemption is judged too: it must name a committed capture that
     really carries no digest, and is a violation once the capture gains one or
     is removed (#12745).
     Content alone cannot tell a stamped capture stripped of `artifact` and
     `source_subject.corpus` from a trimmed projection, so the corpus also
     lists in `report_digest_required` every report that carries a digest, and
     each listed report must still carry one; an entry naming no committed
     report fails. The list is a rule, not a snapshot: a committed report that
     carries a digest and is not listed fails, and a missing or non-array
     `report_digest_required` is a violation rather than a disabled guard
     (#12816).
     Against the accepted base, removing a required entry while its original
     report path still exists fails. Removing the entry together with deleting
     the report is allowed (#12856); the other corpus checks still apply.
     Qualification uses the admission-verified first parent; legacy runs use
     HEAD's first parent read from Git objects (the event payload base can be
     stale once the base branch moves): a PR run must be on the two-parent
     merge checkout and a queue run on the single-parent squash (in a batched
     group that parent is the previous entry), and local runs use the Git
     merge base. Missing or malformed base evidence
     fails closed. This path comparison does not detect relocation and is not
     an authenticity check. Candidate-controlled validator changes require
     independent review; the current gate does not provide trusted-base
     matcher enforcement or validate the legacy PR integration's second parent.
     Scope of the guarantee: the digest is recomputed from the file's own
     bytes, so anyone who can recompute it can bless an edit. The check
     detects a stale or hand-edited capture. It is not a tamper-proof seal and
     is no evidence that the analyzer produced the report. The only sanctioned
     way to change a report is to recapture it with `ripr check --mode draft
     --format repo-exposure-json --root <subject>`.
2a. Validates the case tier before trusting the expectation:
   - `pure` cases are checked-in tiny examples and must not carry
     pinned-external metadata.
   - `pinned_external` cases must carry `external_repo`, `external_command`, a
     40-hex `external_commit`, an existing `external_patch`,
     `runtime_budget_seconds`, and `artifact_budget_bytes`.
   - Missing or unknown tiers fail the gate. A future real-repo case may not
     enter the corpus as an unbounded or branch-floating claim.
2b. Cases may declare typed semantic assertions under `assertions`. Unknown
    assertion types fail closed. Legacy fields such as
    `must_remain_non_promoted` and `expected_promoted` remain compatibility
    aliases, but the canonical corpus shape is the typed assertion list.
    A case may also declare an optional case-level `probe_family` selector:
    a non-empty string judged against each finding's `probe.family`, so one
    fixture can carry both a refused-family control and a promoted-family
    positive control without widening either claim to the whole fixture.
    A selector that matches no finding is a violation, never a vacuous pass,
    and a present-but-malformed `probe_family` (missing, empty, or not a
    string) fails the gate. Assertions without the selector keep judging every
    finding of the source artifact.
    Supported assertion types are:
    - `must_promote`
    - `must_not_promote`
    - `must_report_clean`
    - `must_not_report_clean`
    - `must_disclose_scope`
    - `must_disclose_no_scope`
    - `must_not_disclose_no_scope`
    - `must_disclose_unanalyzed_working_tree`
    - `must_not_disclose_unanalyzed_working_tree`
    - `must_emit_limitation` with `expected_limit_kind`
    - `must_not_emit_limitation`
    - `must_have_verify_command`
    - `must_not_have_verify_command`
    - `must_have_receipt_command`
    - `must_not_have_receipt_command`
    - `must_emit_repair_packet`
    - `must_not_emit_repair_packet`
    - `must_disclose_repair_packet_detail`
    - `expected_repair_packet_detail` with `canonical_gap_id`, `source_file`,
      `source_line`, `target_test`, `assertion_shape`, `authority_boundary`,
      `repair_kind`, `verify_command`, `receipt_command`,
      `allowed_edit_surface`, and `forbidden_files`
    - `must_not_have_contradictory_packet_messaging`
    - `expected_oracle` with `kind` and `strength`
    - `expected_related_test` with `name`, `file`, positive `line`, `kind` and `strength`, plus optional `relation_reason` (pins the related-test relation, e.g. `weak_token_substring` for a test-module-shadowed receiver, #6951)
    - `expected_class` with `class`
    - `maximum_class` with `class`
    - `expected_completeness` with `completeness`
    - `expected_changed_rust_files` with `count`
    - `must_disclose_witness`
    - `must_disclose_limitation_detail`
    - `expected_limitation_detail` with `last_established_edge`,
      `first_unresolved_edge`, and `non_claim`
    - `expected_limitation_route` with `route`
    - `must_not_claim_no_tests_found`
    - `must_see_changed_file` with `path`
   Every `must_not_promote` charter must also declare
   `must_not_report_clean`. Classification ceilings alone are vacuous when a
   re-blessed artifact has no findings; the independent non-clean assertion
   keeps disappearance of the governed subject fail-closed.
3. `must_remain_non_promoted` cases: asserts NO finding's `classification` is
   `exposed`. Also checks that no finding exceeds `expected_max_class` on the
   severity ordering `exposed > weakly_exposed > reachable_unrevealed/no_static_path > *_unknown`.
4. `expected_promoted` (control) cases: asserts at least one finding's
   `classification` is `exposed` (must-not-over-correct guard).
4b. `must_not_report_clean` cases (additive, first-run trust): asserts the
   byte-pinned golden still carries a non-clean signal: findings, a no-scope
   disclosure, an unanalyzed-worktree disclosure, preview-language advisory,
   `limitations[]`, or a named `static_limit_kind`. This guards against a
   re-bless that makes a known unresolved edge or incomplete scope disappear
   into a clean-looking empty result.
4c. `must_emit_limitation` cases (additive, RIPR-SPEC-0114/0115; surfaces
   extended by #3636): asserts the expected limitation kind was emitted on a
   supported surface — at least one finding carries
   `static_limit_kind == expected_limit_kind`, or the check output's
   `test_harnesses[].limitations[].code` emits it (harness-limitation kinds
   such as `registration_unreachable` live only in the harness projection).
   `must_not_emit_limitation` symmetrically forbids non-empty harness
   projections. This is
   an independent assertion (a case may combine it with `must_remain_non_promoted`)
   and guards against a re-bless that silently drops a named limitation back to a
   bare class — e.g. dropping `rust_transitive_reach_unresolved` so a transitive
   reach reads as genuinely untested. A missing or empty `expected_limit_kind`
   is itself a violation.
   Current integration/public-API path cases use
   `rust_integration_public_api_path_unresolved`; generic non-integration helper
   paths continue to use `rust_transitive_reach_unresolved`.
4d. `must_disclose_witness` cases (additive, RIPR-SPEC-0115): asserts at least one
   finding's `evidence` contains the concrete transitive-reach *witness* pointer
   (prose beginning `For example, the test `), and for fixture-backed cases asserts
   `expected/human.txt` exists and surfaces the same exact witness line under
   `Where to look`.
   Independent of the other assertions; guards against a re-bless that drops the
   witness back to the bare 0114 limitation message or lets JSON and human output
   drift apart, regressing the first-run-trust UX.
4d1. `must_disclose_limitation_detail` cases (additive, RIPR-SPEC-0114/0117):
    asserts every finding with `static_limit_kind` carries evidence lines naming
    the last established edge, first unresolved edge, analyzer route, and
    non-claim. For fixture-backed cases, the assertion also requires
    `expected/human.txt` to project the same exact details under `Limitation
    detail`. This guards against a named limitation that tells the user a path is
    blocked but hides where the analyzer stopped or what route would unlock it.
4d1a. `expected_limitation_detail` cases (additive, named-limitation honesty):
    asserts every static limitation in the case carries the exact last
    established edge, first unresolved edge, and non-claim values named by the
    assertion. This makes the user-facing limitation boundary executable corpus
    data instead of accepting any non-empty edge prose.
4d1b. `expected_limitation_route` cases (additive, route-quality seed): asserts
    every static limitation in the case carries the exact `limitation_analyzer_route`
    value named by the assertion. This makes the analyzer backlog route executable
    corpus data instead of unconstrained prose.
4d2. `must_not_claim_no_tests_found` cases (additive, RIPR-SPEC-0115): asserts the
    JSON report does not contain the string `No tests were found` anywhere. For
    fixture-backed cases, the assertion also checks `expected/human.txt`. This is
    for witnessed limitation cases: once RIPR names a candidate test to inspect,
    the same artifact must not also claim no tests were found. It may still say no
    *statically reachable* test path was confirmed.
4e. `must_disclose_scope` cases (additive, first-run trust): asserts the
    byte-pinned `expected/check.json` still carries the report-level scope header
    (`schema_version`, `tool`, `mode`, `root`, and `base`). This guards against a
    re-bless that keeps findings or named limitations but removes the
    machine-readable statement of the analyzed scope.
4f. `must_not_emit_repair_packet` cases (additive, delegation honesty): asserts
    the byte-pinned `expected/check.json` does not contain
    `repair_packet_ready=true` anywhere in the report. This guards against a
    named limitation or non-promoted case becoming delegatable without the full
    repair-packet contract.
4g. `must_not_have_verify_command` and `must_not_have_receipt_command` cases
    (additive, command honesty): assert the report does not contain non-empty
    `verify_command` or `receipt_command` fields. Named limitations use these
    with `must_not_emit_repair_packet` so a re-bless cannot silently turn an
    unresolved edge into a command-shaped handoff while still claiming
    limitation status. `must_have_verify_command` and
    `must_have_receipt_command` are the positive packet-contract controls.
    Fixture-backed cases also assert human output agrees with the command
    contract: positive command assertions must project the same command, while
    negative command assertions must not show a concrete `verify:` or `receipt:`
    command line. Unavailable placeholders such as
    `receipt: unavailable_until_python_gap_ledger` remain status disclosures,
    not receipt commands.
4h. `must_disclose_repair_packet_detail` cases (additive, packet-contract
    honesty): assert a packet-ready report carries the JSON handoff fields users
    and agents need: canonical gap, source/target, edit cage, repair shape,
    verify/receipt commands, must-not-change constraints, and raw evidence refs.
    Fixture-backed cases also assert the human output surfaces the same repair
    packet section with canonical gap, source, target, edit surface, verify,
    receipt, must-not-change, and authority lines.
4h1. `expected_repair_packet_detail` cases (additive, exact packet handoff):
    assert the packet-ready handoff points at the exact canonical gap, changed
    source line, target test, assertion shape, verify/receipt commands, and edit
    cage declared by the corpus case. Fixture-backed cases also assert human
    output carries those exact values. This guards against a structurally
    complete packet silently drifting to the wrong test, wrong command, or wrong
    edit surface.
4i. `must_not_have_contradictory_packet_messaging` cases (additive, projection
    honesty): assert packet-ready findings do not retain blocked preview evidence
    strings such as `gap_state: unknown`,
    `actionability_category: incomplete_repair_packet`, `why_not_actionable:`,
    `repair_route:`, `missing_actionability_fields:`, or non-empty
    `evidence_needed_to_promote:` lines in the rendered JSON evidence. A
    complete packet must project actionable-reading evidence instead of the
    earlier incomplete-packet explanation. Fixture-backed cases also assert
    human output does not retain blocked packet language such as
    `status: not actionable`, `why not actionable:`, `limitation:`,
    `missing fields:`, or `evidence needed:` in the matching packet-ready
    finding section.
4j. `expected_oracle` cases (additive, dialect semantics): assert every finding
    carries the exact `oracle_kind` and `oracle_strength` named by the case.
    Fixture-backed cases also assert `expected/human.txt` projects the same
    oracle kind and strength. This lets the corpus pin framework- and
    dialect-specific oracle semantics directly, for example TypeScript
    execution-context `t.equal(...)` as `exact_value/strong`, `t.truthy(...)` as
    `smoke_only/smoke`, and unsupported or wrong-receiver `t.*` shapes as
    `unknown/unknown`, without allowing human output to drift from the canonical
    JSON result.
4k. `expected_class` cases (additive, projection honesty): assert every finding
    carries the exact `classification` named by the case. Fixture-backed cases
    also assert `expected/human.txt` projects the same classification under the
    human static-exposure output, with exact class-token matching so `exposed`
    cannot be satisfied by `weakly_exposed`. `maximum_class` remains a JSON
    severity ceiling rather than a human projection assertion.
5. PARITY checks: every pure case must declare exactly one of `source_fixture`
   or `source_report`. A `source_fixture` must exist, have
   `expected/check.json`, and NOT be in the manifest-only denylist (so it stays
   covered by `goldens check`). A `source_report` must exist and parse as JSON.
   Each of {python, typescript, rust} must have ≥1 non-promoted case; rust and
   typescript must each have ≥1 control case.
6. FAIL-CLOSED: missing artifact / missing check.json / a non-promoted case
   showing `exposed` / a control losing `exposed` / a language missing coverage
   → non-zero exit + report under `target/ripr/reports/`.

### Pinned external execution

`cargo xtask check-evidence-promotion-honesty --pinned-external` executes
`tier: pinned_external` cases from the same corpus. Clone and network access are
never part of the default gate: `--clone` is required to create or refresh the
bounded checkout cache under
`target/ripr/evidence-promotion-honesty/checkouts`. Without `--clone`, the
runner may only reuse an existing checkout that already contains the exact
commit.

The runner:

1. Reuses or clones the external repository into the bounded cache.
2. Checks out the exact 40-character commit and cleans the checkout.
3. Verifies and applies the checked-in patch.
4. Builds the current `ripr` binary once.
5. Runs `ripr check --root {checkout} --diff {external_patch} --mode fast --json`.
6. Enforces runtime and artifact-size budgets.
7. Enforces semantic assertions such as non-clean output, scope disclosure,
   named limitation, non-promotion, witness disclosure, no-tests contradiction
   rejection, and no repair packet.
8. Resets and cleans the checkout after the run.

The first pinned external case is
`rust_semver_matches_greater_external_limitation` against `dtolnay/semver` at
commit `2c18cc482244f4bb9cc65003b07426c18a79a190`, with the checked-in patch
`fixtures/evidence-promotion-honesty-corpus/patches/semver-matches-greater.diff`.
It asserts that RIPR sees `src/eval.rs`, does not report a clean empty result,
emits `rust_integration_public_api_path_unresolved`, stays at or below `no_static_path`,
does not emit a repair packet, discloses scope plus a witness, and does not
claim no tests were found after naming that witness.

### Corpus summary envelope

Every `check-evidence-promotion-honesty` run writes:

```text
target/ripr/reports/corpus-summary.json
target/ripr/reports/corpus-summary.md
```

The JSON report uses `schema_version: "0.1"` and `kind: "corpus_summary"`.
Each case carries:

```yaml
id:
language:
tier:
status: pass | fail | not_run
result_kind:
message:
runtime_ms:
artifact_bytes:
external_case:
  repo:
  commit:
  patch:
  command:
  runtime_budget_seconds:
  artifact_budget_bytes:
```

Pinned external cases are `not_run` unless `--pinned-external` selects them.
That state is visible but does not fail the pure PR gate. Pinned external rows
carry their launch metadata even when not run, so the envelope still records the
exact repository, commit, patch, command template, and resource budgets that
would be exercised by the external tier. The detailed pinned-external report
uses the same launch metadata for executed cases. Failures must be classified
into one of:

```text
semantic_failure
golden_drift
setup_failure
network_unavailable
runtime_budget_exceeded
artifact_budget_exceeded
unexpected_limitation
unexpected_promotion
```

This separation is part of the product contract: a clone/fetch/cache/setup
problem must not look like a passing product case or an analyzer semantic
regression, and a golden re-bless drift must not look like external network
unavailability.

### Design: share invariant + corpus, NOT per-language matchers

Each language keeps its own taxonomy and matcher functions. The gate enforces
the OUTPUT property (classification in the golden) over the cross-language
corpus. This is intentional: a single invariant over pinned golden outputs
requires no knowledge of why a language classifies something — only what the
golden says.

### Why this catches a dishonest re-bless

If a developer re-blesses a charter fixture from `weakly_exposed` → `exposed`:

1. `goldens check` passes (binary matches the new golden).
2. `check-evidence-promotion-honesty` reads the same golden and finds
   `classification: exposed` for a `must_remain_non_promoted` case.
3. Gate FAILS with a message naming the charter member and explaining that a
   dishonest re-bless was detected.

Reverting the golden restores gate passage. Adding a new charter member to the
corpus prevents the same regression in future.

## Required Evidence

### Corpus manifest

`fixtures/evidence-promotion-honesty-corpus/corpus.json` -- cross-language
pinned adversarial corpus with pure non-promoted charter members, pure control
cases, scope/packet projection cases, TypeScript execution-context oracle cases,
and pinned external real-repo cases. Rust reach-limitation charter members
additionally assert non-clean output, named limitations, witness disclosure,
report scope disclosure, exact limitation detail, exact analyzer route, and no
repair-packet delegation.

Pure cases are tiny checked-in fixtures with byte-pinned `expected/check.json`
reports or byte-pinned `source_report` JSON artifacts for states not expressible
by the standard fixture runner, plus the producer-checked expected projections
described above. The operand-callee later-binding projection is tied to
`operand_callee_identity`'s actual, uniquely selected field finding; the xtask
`later_binding_contract_rejects_false_credit_and_vacuity` control independently
rejects exposed and empty replacements. Pinned external cases are exact real-repo launch
points and must name the upstream repository, command template, exact 40-hex
commit, checked-in patch, runtime budget, and artifact-size budget before the
gate will accept them.

A pure case's corpus `language` label must match a finding language in its
own report or golden — derived from the findings' probe owner prefixes and
probe file extensions and from `changed_files_by_language` entries with a
non-zero file count. When a finding language can be derived and the label is
none of them, the gate fails closed and names the case; a case whose report
carries no derivable finding language (for example an empty or repo-seam
report) leaves its label unconstrained. Relabeling a case never changes its
assertions or classifications.

The corpus summary envelope is the canonical result/failure projection for this
corpus runner. The older `evidence-promotion-honesty.md` and
`evidence-promotion-pinned-external.{json,md}` reports remain detailed
gate-specific artifacts.

### Charter members (must_not_promote)

| id | language | source artifact | vector |
|---|---|---|---|
| py_token_substring | python | python_adversarial_buffer_token | token_substring_coincidence (also `expected_oracle=exact_value/strong`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_mock_call_not_value | python | python_adversarial_mock_call_not_value | mock_call_not_value (also `expected_oracle=mock_expectation/medium`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_dict_sibling_key | python | python_adversarial_dict_field_sibling_key | changed_dict_element_sibling_key_oracle (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_list_sibling_index | python | python_adversarial_list_element_sibling_index | changed_list_element_sibling_index_oracle (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_operator_delta_input_operand | python | python_adversarial_operator_delta_input_operand | operator_only_value_change_input_operand_oracle (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_changed_sink_non_delta_operand | python | python_adversarial_changed_sink_non_delta_operand | changed_sink_token_non_delta_operand (also `expected_class=static_unknown`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_replaced_block_non_delta_operand | python | python_adversarial_replaced_block_non_delta_operand | replaced_block_later_line_non_delta_operand (#7556: the return of a two-line replacement block pairs its own old line; also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_default_value_overridden | python | python_adversarial_default_value_overridden | changed_default_value_explicitly_overridden (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_error_path_untaken_branch | python | python_adversarial_error_path_untaken_branch | changed_exception_type_untaken_branch (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_fstring_length_aggregate | python | python_adversarial_fstring_length_invariant_aggregate | length_invariant_fstring_aggregate_oracle (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| py_local_assignment_operator_input | python | python_adversarial_local_assignment_operator_input | local_assignment_operator_input_oracle (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| ts_broad_tothrow | typescript | typescript_broad_tothrow | cross_family_oracle_seam (also `expected_oracle=broad_error/weak`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| ts_t_truthy_smoke_only | typescript | typescript_t_truthy_oracle | execution_context_truthy_smoke_only (also `expected_oracle=smoke_only/smoke`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| ts_t_wrong_receiver_unknown_oracle | typescript | typescript_t_wrong_receiver_no_oracle | execution_context_wrong_receiver_not_credited (also `expected_oracle=unknown/unknown`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| ts_t_unknown_method_unknown_oracle | typescript | typescript_t_unknown_method_no_oracle | execution_context_unknown_method_not_credited (also `expected_oracle=unknown/unknown`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| ts_negated_t_oracle | typescript | typescript_negated_t_oracle | negated_equality_not_exact_value (also `expected_oracle=relational_check/weak`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| ts_complete_repair_packet_contract | typescript | ts_repair_packet_complete | complete TypeScript repair packet stays weakly_exposed, packet-ready, command-bearing, detail-complete, exact-targeted, and free of blocked packet messaging rather than promoted to exposed |
| rust_weak_error_oracle | rust | weak_error_oracle | non_variant_observing_error_oracle (also `expected_class=weakly_exposed` and `must_not_report_clean`) |
| rust_error_path_sibling_oracle | rust | error_path_sibling_oracle_fake_clean | sibling_oracle_does_not_confirm_error_path (also `expected_class=weakly_exposed` and `must_not_report_clean`) |
| rust_integration_public_api_path_named_limitation | rust | rust_transitive_reach_positive | integration_public_api_path_named_not_silently_clean (also `must_not_report_clean` + `must_disclose_scope` + `must_emit_limitation: rust_integration_public_api_path_unresolved` + `must_not_emit_repair_packet` + no verify/receipt commands + `must_disclose_witness` + `must_disclose_limitation_detail` + `expected_limitation_detail` + `expected_limitation_route: analysis/rust-public-api-transitive-reach` + `must_not_claim_no_tests_found`) |
| rust_integration_public_api_test_helper_chain_named_limitation | rust | rust_transitive_reach_test_helper_chain | test_helper_public_api_path_named_not_silently_clean (also `must_not_report_clean` + `must_disclose_scope` + `must_emit_limitation: rust_integration_public_api_path_unresolved` + `must_not_emit_repair_packet` + no verify/receipt commands + `must_disclose_witness` + `must_disclose_limitation_detail` + `expected_limitation_detail` + `expected_limitation_route: analysis/rust-public-api-transitive-reach` + `must_not_claim_no_tests_found`) |
| rust_macro_reach_named_limitation | rust | rust_macro_reach_limitation | macro_reach_named_not_silently_clean (also `must_not_report_clean` + `must_disclose_scope` + `must_emit_limitation: rust_macro_reach_unresolved` + `must_not_emit_repair_packet` + no verify/receipt commands + `must_disclose_witness` + `must_disclose_limitation_detail` + `expected_limitation_detail` + `expected_limitation_route: analysis/rust-macro-aware-reach` + `must_not_claim_no_tests_found`) |
| rust_macro_wrapped_test_call_named_limitation | rust | rust_macro_wrapped_test_call_limitation | direct_test_macro_call_named_not_silently_clean (also `must_not_report_clean` + `must_disclose_scope` + `must_emit_limitation: rust_macro_wrapped_test_call_unresolved` + `must_not_emit_repair_packet` + no verify/receipt commands + `must_disclose_witness` + `must_disclose_limitation_detail` + `expected_limitation_detail` + `expected_limitation_route: analysis/rust-macro-aware-reach` + `must_not_claim_no_tests_found`) |
| rust_macro_wrapped_assertion_named_limitation | rust | rust_macro_wrapped_assertion_limitation | custom_assertion_macro_named_not_silently_clean (also `must_not_report_clean` + `must_disclose_scope` + `must_emit_limitation: rust_macro_wrapped_assertion_unresolved` + `must_not_emit_repair_packet` + no verify/receipt commands + `must_disclose_witness` + `must_disclose_limitation_detail` + `expected_limitation_detail` + `expected_limitation_route: analysis/rust-macro-assertion-oracle` + `must_not_claim_no_tests_found`) |
| rust_same_method_other_type | rust | rust_adversarial_same_method_other_type | method_owner_same_name_different_impl_type_identity (also `expected_class=reachable_unrevealed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| rust_free_function_receiver_qualified_call | rust | rust_adversarial_free_function_receiver | free_function_receiver_qualified_call_not_direct_owner_call (also `expected_class=no_static_path`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| rust_equality_operator_edit_table_rows_not_reached_not_exposed | rust | equality_operator_edit_table_rows_not_reached | equality_boundary_input_cannot_activate_an_operator_edit_that_agrees_at_equality (also `expected_class=infection_unknown`, `expected_finding_count=1`, `must_not_report_clean`, and `must_not_promote`) |
| rust_atomic_ordering_swap_strong_object_oracle_not_exposed | rust | atomic_ordering_swap_strong_object_oracle | atomic_ordering_only_call_or_returned_operation_edit_cannot_borrow_a_strong_value_oracle (statement `store` and returned `compare_exchange(..).is_ok()`, #9080; also `expected_class=static_unknown`, `expected_finding_count=2`, `must_not_report_clean`, and `must_not_promote`) |
| rust_macro_passthrough_sibling_binding_not_promoted | rust | macro_passthrough_sibling_item_macro_binding | identity_item_macro_wrapped_test_with_sibling_binding_macro_never_promoted (predicate-family probe only; the fixture's second, return_value probe is not separately pinned) (also `expected_class=no_static_path`, `expected_finding_count=1`, `must_not_report_clean`, and `must_not_promote`) |
| rust_shared_error_variant_proximity_other_owner | rust | rust_adversarial_shared_error_variant_proximity | shared_error_variant_same_file_pin_on_other_owner_not_confirmed (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, and no repair packet or receipt command) |
| perl_preview_card_advisory_no_repair_packet | perl | reports/perl-preview-advisory-no-packet.json | perl_preview_card_advisory_only (also `expected_class=weakly_exposed`, production-shaped `perl_preview_card.v1`, `must_not_report_clean`, `must_disclose_scope`, no `verify_command`/`receipt_command` delegation fields, no promotion, and no repair packet) |
| scope_committed_diff_changed_rust_file | rust | boundary_gap | committed_diff_changed_file_scope_count (also `must_not_report_clean` + `must_disclose_scope` + `expected_changed_rust_files: 1` + no verify/receipt commands + no repair packet + `expected_class: weakly_exposed`) |
| scope_no_scope_empty_not_clean | rust | reports/scope-no-scope-empty-not-clean.json | empty_result_no_scope_disclosure_not_clean (also `must_disclose_no_scope`) |
| scope_unanalyzed_worktree_empty_not_clean | rust | reports/scope-unanalyzed-worktree-empty-not-clean.json | empty_base_head_dirty_worktree_disclosure_not_clean (also `must_disclose_unanalyzed_working_tree`) |
| scope_worktree_dirty_analyzed_not_excluded | rust | reports/scope-worktree-dirty-analyzed-not-excluded.json | dirty_worktree_explicitly_analyzed_not_reported_excluded (also `must_see_changed_file: src/lib.rs`, `expected_changed_rust_files: 1`, `must_disclose_scope`, `must_not_disclose_no_scope`, `must_not_disclose_unanalyzed_working_tree`, no verify/receipt commands, and no repair packet) |
| scope_limited_empty_not_clean | rust | reports/scope-limited-empty-not-clean.json | empty_limited_scope_not_clean (also `expected_completeness: limited`) |
| ts_same_method_other_class | typescript | typescript_adversarial_same_method_other_class | method_owner_same_name_different_class_identity (also `expected_class=no_static_path`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| ts_imported_function_name_collision | typescript | typescript_reexport_no_false_credit | imported_function_name_collision_barrel_reexport_identity (also `maximum_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| ts_decorator_indirection_limit | typescript | typescript_static_limit_taxonomy | decorator_indirection_named_limitation_not_promoted (also `must_emit_limitation: decorator_indirection`, `maximum_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| ts_dynamic_dispatch_limit | typescript | typescript_static_limit_taxonomy | dynamic_dispatch_named_limitation_not_promoted (also `must_emit_limitation: dynamic_dispatch`, `maximum_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| ts_missing_import_graph_limit | typescript | typescript_static_limit_taxonomy | unresolved_import_missing_import_graph_named_limitation (also `must_emit_limitation: missing_import_graph`, `maximum_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| ts_hoc_wrapped_owner | typescript | typescript_adversarial_hoc_wrapped_owner | higher_order_wrapper_obscures_owner_identity (also `expected_class=static_unknown`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| ts_token_substring | typescript | typescript_adversarial_token_substring | token_substring_coincidence (also `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| ts_render_reaches_unobserved_sink | typescript | typescript_adversarial_render_unobserved_sink | render_test_reaches_not_observes_changed_sink (also `expected_class=static_unknown`, `maximum_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| ts_owner_identity_after_insertion | typescript | typescript_adversarial_owner_identity_after_insertion | stale_line_owner_identity_after_insertion (also `maximum_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_same_sub_other_package | perl | reports/perl_same_sub_other_package.json | same_sub_name_other_package_package_reference_downgrade (also `expected_oracle=exact_value/strong`, `expected_class=reachable_unrevealed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_import_alias_defining_package | perl | reports/perl_import_alias_defining_package.json | imported_alias_defining_package_mismatch_package_reference_downgrade (also `expected_oracle=exact_value/strong`, `expected_class=reachable_unrevealed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_moose_accessor_indirection | perl | reports/perl_moose_accessor_indirection.json | moose_accessor_generated_symbol_boundary_named_limitation (also `must_emit_limitation: metaprogramming`, `expected_class=static_unknown`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_monkeypatch_symbol_table | perl | reports/perl_monkeypatch_symbol_table.json | monkeypatch_or_symbol_patch_boundary_named_limitation (also `must_emit_limitation: metaprogramming`, `expected_class=static_unknown`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_mocked_module_unrelated_assertion | perl | reports/perl_mocked_module_unrelated_assertion.json | mocked_module_strong_oracle_observes_unrelated_sink (also `expected_oracle=exact_value/strong`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_dynamic_require_eval_dispatch | perl | reports/perl_dynamic_require_eval_dispatch.json | dynamic_require_eval_dispatch_boundary_named_limitation (also `must_emit_limitation: metaprogramming`, `expected_class=static_unknown`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_token_substring | perl | reports/perl_token_substring.json | token_substring_observed_sink_not_aligned (also `expected_oracle=exact_value/strong`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_fixture_setup_no_discrimination | perl | reports/perl_fixture_setup_no_discrimination.json | fixture_harness_reaches_not_discriminates_fixture_setup_downgrade (also `expected_oracle=exact_value/strong`, `expected_class=reachable_unrevealed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |
| perl_direct_owner_advisory_positive | perl | reports/perl_direct_owner_advisory_positive.json | direct_owner_call_relation_fires_advisory_only (also `expected_oracle=exact_value/strong`, `expected_class=weakly_exposed`, `must_not_report_clean`, `must_disclose_scope`, no verify/receipt commands, and no repair packet) |

### Pinned external cases

| id | language | external repo | commit | vector |
|---|---|---|---|---|
| rust_semver_matches_greater_external_limitation | rust | `https://github.com/dtolnay/semver` | `2c18cc482244f4bb9cc65003b07426c18a79a190` | semver public API to internal transitive reach must disclose `rust_integration_public_api_path_unresolved` with exact limitation detail and route `analysis/rust-public-api-transitive-reach`, no verify/receipt commands, not clean or actionable |

### Control cases (including must_promote)

| id | language | source artifact |
|---|---|---|
| rust_strong_error_oracle_control | rust | strong_error_oracle |
| rust_unwrap_err_variant_positive_control | rust | unwrap_err_variant_positive |
| rust_same_method_owner_type_positive_control | rust | rust_same_method_owner_type_positive (`must_promote`; the current after-expression return_value finding stays `exposed`; the faithfully represented before-expression duplicate is reconciled by RIPR-SPEC-0001, no repair packet or receipt command) |
| rust_split_test_boundary_oracle_return_value_pin / rust_boundary_pairing_sibling_owner_return_value_pin / rust_boundary_pairing_sibling_element_return_value_pin | rust | fixtures/split_test_boundary_oracle, fixtures/boundary_pairing_sibling_owner, fixtures/boundary_pairing_sibling_element (`probe_family=return_value`, `must_not_promote`, `maximum_class=weakly_exposed`; a whole-return owner pin on a far input, or on the sibling owner's boundary call, cannot tell the changed comparison from its old form, so the returned comparison pairs like its `predicate` twin; #16114 inverts the earlier `exposed` reading) |
| rust_returned_comparison_same_test_boundary_pin_control | rust | fixtures/returned_comparison_same_test_boundary_pin (`probe_family=return_value`, `must_promote`, `maximum_class=exposed`; one test asserts `gate(10) == true` and `gate(9) == false`, so the same-test pairing holds and the return_value finding stays `exposed`) |
| rust_owner_pin_direct / rust_owner_pin_called_closure | rust | matched RIPR-SPEC-0197 effective-test controls: exactly one return-value finding, `must_promote`, `expected_class=exposed` |
| rust_owner_pin_err_return_guard / rust_owner_pin_err_return_guard_not_equality | rust | matched RIPR-SPEC-0197 lone-equality controls: the twin of `if weight(4) != 12 { return Err(..) }` reads `exposed` (`must_promote`); an `==` guard, `assert!(weight(4) >= 12)` and an equality or-ed with a flag stay `weakly_exposed` (`must_not_promote`, `maximum_class=weakly_exposed`) |
| rust_owner_pin_err_return_guard_shadowed_err | rust | compiled wrong-implementation control (#7063 review): a `fn Err` returning `Ok` shadows the prelude variant, so the identical guard twin stays `weakly_exposed` (`must_not_promote`, `maximum_class=weakly_exposed`); the wrong library still passes |
| rust_owner_pin_uncalled_closure / rust_owner_pin_shadowed_assertion | rust | matched ineffective-test controls: exactly one finding, `must_not_promote`, `maximum_class=reachable_unrevealed`; wrong compiled library still passes |
| rust_owner_pin_expired_closure_binding / rust_owner_pin_deferred_closure_binding / rust_owner_pin_macro_operand_return / rust_owner_pin_macro_return | rust | independent-review execution traps: exactly one finding, `must_not_promote`, `maximum_class=reachable_unrevealed` |
| rust_owner_pin_if_false / rust_owner_pin_unpolled_async | rust | deferred/conditional execution controls: exactly one finding, `must_not_promote`, `maximum_class=reachable_unrevealed` |
| rust_owner_pin_token_overlap | rust | token-confirmation bypass control: exactly one finding, `must_not_promote`, `expected_class=reachable_unrevealed` |
| rust_owner_pin_token_direct / rust_owner_pin_token_called_closure | rust | token-bearing positive controls: exactly one finding, `must_promote`, `expected_class=exposed` |
| rust_owner_pin_no_assertion | rust | removal control: exactly one finding, `expected_class=reachable_unrevealed` |
| rust_owner_pin_unknown_singleton | rust | original-cardinality control: refusing an equality cannot manufacture an Unknown-helper match; exactly one return-value finding remains `reachable_unrevealed` |
| rust_base_cfg_reexport_twin | rust | The base test calls a cfg-only stand-in for an unchanged re-export. Exactly one return-value finding must stay at or below `propagation_unknown`. |
| rust_owner_pin_nested_test / rust_owner_pin_cfg_false_module / rust_owner_pin_cfg_false_file / rust_owner_pin_cfg_attr_module / rust_owner_pin_out_of_line_cfg | rust | non-collectable test controls: one collected runtime smoke/outer test, one return-value finding, `expected_class=reachable_unrevealed` and `must_not_promote` |
| ts_strong_oracle_control | typescript | typescript_strong_oracle |
| ts_ava_t_is_exact_value | typescript | ts_runner_detect_ava_devdep (`expected_oracle=exact_value/strong`, `expected_class=exposed`, no repair packet or receipt command) |
| ts_tape_equal_exact_value | typescript | typescript_tape_equal_oracle (`expected_oracle=exact_value/strong`, `expected_class=exposed`, no repair packet or receipt command) |
| ts_node_expect_failure_no_credit | typescript | ts_node_expect_failure_no_credit (a Node `expectFailure` test is the only related test: `expected_class=no_static_path`, never promoted, no repair packet or receipt command) |
| ts_node_ordinary_test_control | typescript | ts_node_ordinary_test_control (same test without `expectFailure`: `expected_oracle=exact_value/strong`, `expected_class=exposed`) |
| ts_dynamic_expected_incomplete_packet | typescript | typescript_dynamic_assertion_unresolved (`expected_oracle=exact_value/strong`, `expected_class=weakly_exposed`, `maximum_class=weakly_exposed` because `clamp(-5, 0, 10)` does not reach the changed `value < min` boundary under the RIPR-SPEC-0027 boundary witness, no repair packet or receipt command) |
| ts_same_method_owner_identity_positive_control | typescript | typescript_same_method_owner_identity_positive (`expected_oracle=exact_value/strong`, `expected_class=exposed`, no repair packet or receipt command) |
| perl_sink_aligned_positive_control | perl | reports/perl_sink_aligned_positive_control.json (`expected_oracle=exact_value/strong`, `expected_class=exposed`, no repair packet or receipt command) |
| scope_clean_complete_empty_may_be_clean | rust | reports/scope-clean-complete-empty-may-be-clean.json (`expected_changed_rust_files: 0`) |

### TypeScript/JavaScript and Perl family coverage (issue #1983)

The corpus covers the cross-language false-promotion families shared by the
TypeScript/JavaScript and Perl preview tiers. The invariant and the corpus are
shared; the per-language matchers stay separate (different taxonomies,
different edge policies).

TypeScript/JavaScript families and their charter coverage:

| family | corpus case | expected state |
|---|---|---|
| same method name on a different class/receiver | `ts_same_method_other_class` | `no_static_path` (receiver identity required) |
| imported function name collision across modules | `ts_imported_function_name_collision` | `maximum_class=weakly_exposed` (barrel re-export resolves to the other module) |
| decorator wrapper obscuring the owner | `ts_decorator_indirection_limit` | `must_emit_limitation: decorator_indirection`, not promoted |
| higher-order wrapper obscuring the owner | `ts_hoc_wrapped_owner` | `static_unknown` (closure reach only, #13592; wrapper boundary stays opaque, no oracle borrowed) |
| token substring collision | `ts_token_substring` | `weakly_exposed` (call-boundary match, heuristic-only link) |
| component/render test reaches but does not observe the changed sink | `ts_render_reaches_unobserved_sink` | `static_unknown`, `maximum_class=weakly_exposed` (reach through a same-module caller cannot borrow the strong assertion) |
| stale line/owner identity after an insertion | `ts_owner_identity_after_insertion` | `maximum_class=weakly_exposed` (post-insertion owner identity; sibling oracle not borrowed) |
| dynamic dispatch / unresolved import | `ts_dynamic_dispatch_limit`, `ts_missing_import_graph_limit` | named limitations, not promoted |

Perl families and their charter coverage. Perl cases are `source_report`
cases: the standard fixture runner builds `ripr` with default features
(rust/typescript/python), and the Perl adapter is a feature-gated
(`lang-perl`) fact-packet consumer, so Perl findings are not expressible as
`goldens check` fixtures. Each byte-pinned report under
`fixtures/evidence-promotion-honesty-corpus/reports/` is real consumer output,
regenerated from the checked-in hand-authored `ripr-perl-facts-v1` packet of
the same name under
`fixtures/evidence-promotion-honesty-corpus/perl-packets/` with:

```bash
cargo build -p ripr --features lang-perl
ripr check --perl-facts fixtures/evidence-promotion-honesty-corpus/perl-packets/<case>.json \
  --base origin/main --json \
  > fixtures/evidence-promotion-honesty-corpus/reports/<case>.json
```

Run it in a checkout whose diff against `origin/main` is non-empty. On a
clean checkout the command exits 2 with "analysis outcome NoScope requires
every count to be zero". This note stands until that defect is fixed.

The `perl_return_without_concrete_discriminator` case uses the existing
`fixtures/perl_lsp_facts_exporter/expected/ripr-perl-source-test-oracle-facts-v1.json`
packet with `patches/14842-perl-return.diff`. Its report retains the return
finding and advisory guidance. Capture it with the Perl-enabled command above
using `--diff` for that patch, then make the checkout paths in navigation
commands repository-relative. The companion fixture test
`perl_actionability_proptest_fixture_is_actionable` exercises the same
unmodified packet in the private strict mapper and checks both concrete
discriminator channels as positive controls.

The packet is the input (the tempting wrong relation or boundary is encoded
there); the report is the byte-pinned consumer output the gate enforces.
Packet fingerprints follow the `recompute_packet_fingerprint` recipe in
`crates/ripr/src/analysis/language/perl/mod.rs`; the consumer rejects a stale
or tampered fingerprint at ingestion.

| family | corpus case | expected state |
|---|---|---|
| same sub/method name in another package | `perl_same_sub_other_package` | `reachable_unrevealed` (package-reference downgrade) |
| imported alias vs defining package | `perl_import_alias_defining_package` | `reachable_unrevealed` (package-reference downgrade) |
| Moose/accessor indirection | `perl_moose_accessor_indirection` | `static_unknown` + `must_emit_limitation: metaprogramming` (generated-symbol boundary) |
| monkey patch / symbol-table mutation | `perl_monkeypatch_symbol_table` | `static_unknown` + `must_emit_limitation: metaprogramming` |
| mocked module / unrelated strong assertion | `perl_mocked_module_unrelated_assertion` | `weakly_exposed` (observed sink does not align to the changed observable) |
| dynamic require/eval dispatch | `perl_dynamic_require_eval_dispatch` | `static_unknown` + `must_emit_limitation: metaprogramming` |
| token substring collision | `perl_token_substring` | `weakly_exposed` (sink alignment requires exact equality) |
| fixture/harness test reaches but does not discriminate | `perl_fixture_setup_no_discrimination` | `reachable_unrevealed` (fixture-setup relations are advisory-only) |
| `isnt` rejects one value (producer grades it `strong_exact`) | `perl_isnt_is_not_exact` | `reachable_unrevealed` (RIPR-SPEC-0235 rule 17; oracle read as smoke) |

Rust family coverage for same-method-other-impl identity (#4760):

| family | corpus case | expected state |
|---|---|---|
| same trait method name on a different impl type | `rust_same_method_other_type` | `reachable_unrevealed` (name-only; a name-token relation never credits an oracle, #9169) |
| true owner constructed and observed | `rust_same_method_owner_type_positive_control` | `exposed` (`direct_owner_call`) |
| workspace-trait impl no source names, beside a same-file test of another function | `rust_unreached_workspace_trait_impl_borrows_no_oracle` | `no_static_path` (only a foreign trait's impl is dispatched without spelling its method; #9169) |
| impl of a trait declared in a sibling workspace crate, beside a same-leaf-name file's doctest | `rust_cross_crate_trait_impl_borrows_no_doctest` | `no_static_path` (a trait imported from a workspace member is the workspace's; the same-crate control reads the same; #10061) |
| changed `Display::fmt` (a foreign trait's method) with no related test, in diff mode | `given_foreign_trait_impl_with_no_related_test_when_classified_then_reach_is_undecided` | `infection_unknown`, reach `weak` (formatting, operators and generic code run it without spelling its name; #12900) |
| the same body under a trait the workspace declares, and a plain function no source names | the same unit test | `no_static_path` (no dispatch allowance) |
| owner whose only naming is a same-named call (`self.inner.get()`) inside its own body, beside an unrelated same-file test | `rust_owner_self_body_same_name_no_unseen_reach` | `no_static_path` (#10160) |
| the same owner with a caller (`self.get()`) outside its body | `rust_owner_self_body_same_name_with_caller_control` | `weakly_exposed` (reach stays undecided; fixtures differ only by that caller) |
| two impls of one generic trait on a type (`From<u32>`, `From<&str>`), the test calling the other impl with a typed argument | `rust_generic_trait_sibling_impl` | `reachable_unrevealed`, relation `weak_token_substring` (the argument type at the call site names the sibling impl, so the call is not a direct call of the changed owner; an argument whose type is not read from the call keeps the previous relation; #14074) |
| the same two impls, the test calling `Cents::from(2)` with an unsuffixed integer | `rust_generic_trait_sibling_impl_inferred_literal` | `reachable_unrevealed`, relation `weak_token_substring` (an integer literal is never `&str`; an unsuffixed or string literal rules out only a primitive owner argument, since an alias may take it; #14074) |
| `impl Add<u32> for Meters` beside `impl Add<Meters> for Meters`, the diff changing the `Add<Meters>` body, the test calling `Meters(1).add(2u32)` by name with no `+` or `sum` | `rust_generic_trait_sibling_impl_named_operator` | `reachable_unrevealed`, relation `weak_token_substring` (a named operator call is read like any trait method when no operator token could run the owner unnamed; #14074) |
| private owner whose only same-file test is a compile-time `assert_*::<T>()` check | `rust_compile_time_marker_test_no_observation` | `reachable_unrevealed`, observation `no` (a zero-argument turbofish helper call passes no value and is not an oracle; #10091) |
| same owner with that marker test beside a test that calls it and asserts its value | `rust_asserting_same_file_test_positive_control` | `exposed` (`direct_owner_call`; the marker neither earns nor withdraws credit; #10091) |

Dispatch-caller reach rule (heck, #18342): nothing spells a `Display`/`Debug` `fmt`, so a changed owner called only from one (`transform` inside `impl Display for AsKebab { fn fmt }`) has a helper chain that stops at `fmt`. Two rules keep it from reading `no_static_path` while tests do format the value. (1) Edge: the one production function in the `fmt` owner's file whose body formats a value of the impl's self type through the impl's trait, under the same typing rules a test's formatting dispatch uses (one declaration of the type, one `fmt` for that trait and type, a constructor-literal or typed-`let` receiver, a matching `{}`/`{:?}` placeholder, no inherent `to_string`, no rebound macro, live code only), is the hop above `fmt` (`to_kebab` with `AsKebab(s).to_string()`). The hop carries reach only, never a forwarded result, so it can relate tests but not lend them a value pin. A caller body that declares or imports anything (`struct`, `enum`, `union`, `type`, `use`, `as`, `impl`, `trait`, `mod`, or a nested `fn`, whose body runs only when called) is not read, and two such functions, or one in another file, give no edge (fixture `display_dispatch_callee_reach`). (2) Allowance: when no test relates and the helper chain holds a caller that is a method of a trait the workspace does not declare, reach is `weak` ("No test is seen calling fmt, which calls transform") instead of ruled out, the #9342 allowance one hop up. It adds no relation, oracle or credit (fixture `display_dispatch_ambiguous_callers`). It does not apply when that trait method's name (any name, not only the RIPR-SPEC-0114 implicit-dispatch list) is shared by two or more production trait impl methods in the index, which covers the RIPR-SPEC-0114 trait-dispatch ambiguity (#11719), whose class stays `no_static_path` because a test formatting another type runs another impl. An owner whose only caller is an unnamed inherent or free function keeps `no_static_path` in both fixtures.

Several dispatch callers and trait method entries (heck, #18589): heck's `transform` runs inside eight `Display::fmt` impls, each formatted by its own `impl ToXCase for str { fn to_x_case(&self) { AsXCase(self).to_string() } }`. (1) When tests reach more than one caller of a changed helper and every reached production chain already carries reach only (a dispatch or macro hop), the chain through the first such caller in source order (file, then line) stands: each of those chains relates tests and lends no value, so the choice decides no oracle. A reached chain that would bind a value keeps the multi-caller decline. (2) A chain entry that is a trait impl method taking `self` relates a test in the owner's package that calls it on a receiver the typed trait receiver reading (`typed_receiver_runs_trait_impl`, the same reading a changed trait impl method owner uses) types as the impl's self type, unless the test rebinds that type. A receiver of another type implementing the same trait (`Plain::new(..).to_kebab()`), an untyped receiver, a type with another method of the name, or a standard trait or primitive inherent method of the name relates nothing (fixture `display_dispatch_trait_entry`). The relation is `helper_owner_call` reach; the reach-only hop below it still lends no value pin.

Sibling-crate trait rule (#10061): a trait named through a workspace member crate (`use rcore::Stream;` or `impl rcore::Stream for ..`) is the workspace's only when some workspace member's sources declare a trait of that name, resolved on demand from the member directories when the diff index does not hold the member. That on-demand read skips every directory the workspace walk never enters (`fixtures`, `node_modules`, `target`, `.ripr`, dot-directories), so a trait declared only in a compile-fail fixture declares none and the impl keeps the allowance (#14068). A member outside the workspace root (`members = ["../shared"]`) is read the same way although the workspace walk never reaches it, so the classified cache key carries its directory spelling, its manifest text and its sorted trait names: a trait added there, or a manifest change, is a cache miss, an edit there that declares no trait is not, and a workspace with every member below the root keeps its key (#15040). A member that merely re-exports a foreign trait (`pub use std::fmt::Display;`) declares none, so the impl keeps the #9342 dispatch allowance (fixture `member_reexport_foreign_trait_keeps_dispatch_allowance`), and a direct owner call keeps its evidence (fixture `cross_crate_trait_impl_direct_owner_positive`). Limits, none of which gain behavior there: a glob import of a member's trait (`use rcore::*;`), a re-export of a member trait through the impl's own crate (`pub use rcore::Stream;` then `use crate::Stream;`), a trait generated by a macro, a leading-`::` path (`::rcore::Stream`), a dependency renamed with `package =` and a trait declared in the root package itself (only member directories are scanned) are not recognized and keep the foreign-trait reading, so those impls can still borrow a same-leaf-name oracle (fail-open). `[workspace] members` globs that are not a trailing `/*` are not expanded (pre-existing). A member that declares a trait with a std name (`Display`) while another member re-exports the std one reads as the workspace's (fail-closed: credit withheld). The member scan runs once per analysis, only when a member-rooted trait impl is met, and never per function. `cross_crate_trait_impl_direct_owner_positive` is an over-refusal guard, not a discriminator: `cross_crate_trait_impl_borrows_no_doctest` discriminates the refusal and `member_reexport_foreign_trait_keeps_dispatch_allowance` discriminates the declaration requirement.

Foreign-trait dispatch rule (#12900): in diff mode a probe whose resolved owner is a method of a trait the workspace does not declare (`Display::fmt`, `Add::add`, `Arbitrary::arbitrary`) and that has no related test reads reach `weak` (low confidence) instead of `no`, so the class is `infection_unknown`, never `no_static_path`. `owner_runs_through_language_dispatch` is the trait-impl clause of `owner_may_be_reached_unseen` alone, so the rule does not widen to "named elsewhere" (a private helper reached through a caller keeps `no_static_path`; transitive reach is separate). Methods of workspace-declared traits and plain functions are unchanged.

Own-body naming rule (#10160): `owner_may_be_reached_unseen` ignores namings of the owner inside the owner's own body, because that body cannot run before the owner is entered and the entry spells the name outside it (a field call such as `Cell::get`, or real recursion). It counts namings across all sources and subtracts the namings in the owner's verbatim parser-backed body (`item.has_body`); an owner without parser facts, any caller, any same-named call on another receiver in a different function, a doc or a macro keeps the allowance, so receivers are not told apart outside the owner (fail closed). The body and total counts come from the same indexed source snapshot, and a same-named method in another impl of the same file names the owner outside its body, so it keeps the allowance. Both the per-owner and batch paths apply it (unit test `a_name_inside_the_owners_own_body_is_not_an_unseen_caller`).

Compile-time marker rule (#10091): a call spelled `assert_*::<T>()` (a turbofish callee and an empty argument list, such as `assert_send_sync::<Wrapper>();`) is a compile-time trait-bound check. Its generic parameters are types, so it passes no value to compare, and the `assert_` name alone no longer makes it an unknown-strength oracle: the test reads as having no assertion, and a same-file (`same_test_file`) test of that shape can no longer earn `observation yes` through the single-assertion fallback or lift a finding to `weakly_exposed`. A call with any argument (`assert_send_sync::<W>(value)`) and a helper without a turbofish keep the name-only recognition. The refusal is by shape, not by callee: every zero-argument turbofish call is dropped, including a helper that reads ambient state (`assert_valid::<Config>()`), a method form (`checker.assert_ready::<T>()`) and a fallible form (`assert_ok::<T>()?`). That is a known fail-closed over-refusal on the observation axis only; the method form is pinned as a refusal in the unit test. The check is line-based and reads only the first callee of a line, so a multi-statement line (`foo(); assert_send::<T>();`) is judged by `foo`: the lexical extractor read no assertion fact from that exact line before this change and reads none now, so this change neither refuses nor admits it, and a marker call reached only by another statement-splitting path is not covered (fail-open, not measured). Reach: the fixtures give the owner a caller (`peek`) so reach stays weak; an owner named only inside its own body reads `no_static_path` regardless (#10160), which would hide the marker rule. `compile_time_marker_test_no_observation` discriminates the refusal (the helper call is the only difference from the oracle-bearing reading) and `asserting_same_file_test_positive_control` is the over-refusal guard.

The foreign-import scan that decides whether a bare trait name is the workspace's masks comments and string and character literals before reading `use` items (the shared `mask_comments_and_strings`), so a `//` or `/*` inside a literal cannot hide `use std::ops::Add;` (#10050). Unit tests in `classify/reach.rs` pin both the per-owner and batch unseen-reach paths.

Rust family coverage for free-function receiver identity (#7006):

| family | corpus case | expected state |
|---|---|---|
| receiver-qualified-only call against a free-function owner | `rust_free_function_receiver_qualified_call` | `no_static_path` (method-call syntax never resolves to a free function, and no other spelling can reach it unseen; #13080) |

Primitive literal receiver rule (#17944): a trait impl method on a primitive
self type (`impl Shout for str`, `impl Avg for i32`) is reached by a method
call whose receiver is a literal of that type by its spelling: a string
literal (plain or raw) is a `str`, a char a `char`, `true`/`false` a `bool`,
`b'a'` a `u8`, and a numeric literal only with its type suffix (`14i32`). The
typed-receiver rules for trait impls still apply, with "the name declares one
workspace type" read for a primitive as "no workspace type declares it", and no
`use .. as str` in the impl's file. An unsuffixed number (`14.avg(16)`) stays
name-only, since inference may pick another impl, and a byte string
(`b"ab"`) is an array, not a `str`. A method name that the primitive
families also define as an inherent method (`to_uppercase`, `abs`, `trim`)
is withheld: Rust's method probe picks the inherent method first, so
`"ab".to_uppercase()` never runs `impl Loud for str`. Unit tests in
`classify/related_tests/trait_receiver/tests.rs` pin both directions.

Positive controls (same-entity relations must still fire; preview/advisory
per support policy, no gate, badge, or RIPR Zero role):

- `ts_same_method_owner_identity_positive_control` — true receiver identity
  (`new TokenValidator(...)` + exact-value assertion) keeps `exposed`.
- `rust_same_method_owner_type_positive_control` — true receiver identity
  (`let it = WhileSome { … }` + exact-value assertion) keeps `exposed`.
- `perl_sink_aligned_positive_control` — direct owner call with a strong
  oracle whose observed sink exactly aligns to the changed observable keeps
  `exposed` (already-observed).
- `perl_direct_owner_advisory_positive` — direct owner call with a strong
  owner-targeted oracle but no observed-sink fact stays `weakly_exposed`,
  advisory only.

#### Resolved live finding: TypeScript owner-module mock over-credit

**Resolved by #2269 (PR #2272).** The Function/ArrowFunction owner path in
`owner_call_relation` now applies the same `test_mocks_owner_module` guard
the Method/ClassMethod/ModuleFunction paths already applied, so no owner-call
relation is credited when the test mocks the changed owner's own module; the
finding lands at `weakly_exposed` with the `mocked_module` limitation
disclosed and `repair_packet_ready: false`. The graduated corpus case
`ts_mocked_owner_module_unrelated_assertion` (fixture
`fixtures/typescript_adversarial_owner_module_mock`) is now a charter member
with `must_not_promote` and `maximum_class: weakly_exposed`.

The issue #1983 family "mocked module or dependency with unrelated assertion"
had one uncovered TypeScript arm that could not be a charter member while the
analyzer over-credited it. Historical reproduction (base `97acf1a4`):

```bash
# workspace: src/discount.ts exports applyDiscount; tests/discount.test.ts
# adds `jest.mock('../src/discount')`, stubs the mock, and asserts
# `expect(result).toBe(90)`.
ripr check --root <workspace> --diff <predicate-change.diff> --mode fast --json
```

Actual: `classification: exposed` with `static_limit_kind: mocked_module`
(`relation_reason: direct_owner_call`, `oracle_kind: exact_value/strong`).
Expected: at most `weakly_exposed` — when the mocked module IS the changed
owner's module, the owner call executes the mock, not the changed code, so a
strong oracle on the stubbed return value cannot observe the changed sink.
The named `typescript_mock_only_observer` limitation is emitted and
`repair_packet_ready` stays `false`, but the exposure class over-credits:
`receiver_owner_call_relation` / `class_method_owner_call_relation` apply the
`test_mocks_owner_module` guard for Method/ClassMethod/ModuleFunction owners,
while the Function/ArrowFunction owner path in `owner_call_relation`
(`crates/ripr/src/analysis/language/typescript/related_tests.rs`) credits
`DirectOwnerCall` without that guard. This is a candidate false-`exposed`
finding for a follow-up analyzer PR (production matcher change is out of
scope here); no golden was blessed for this state and no corpus case was
added, because a `must_not_promote` entry would correctly fail the gate until
the matcher is fixed. The dependency-mock arm (the test mocks a *different*
module than the owner) is already pinned by
`fixtures/typescript_mocked_module_limit`, and the equivalent Perl family
(`perl_mocked_module_unrelated_assertion`) stays `weakly_exposed`.

### Validation by `check-fixture-contracts`

`validate_evidence_promotion_honesty_corpus` is called from
`check_fixture_contracts()` to verify the corpus is structurally valid (no
duplicate ids, pure source artifacts exist, fixture-backed cases have
`expected/check.json`, fixture-backed cases are not manifest-only, parity
language coverage). This runs in CI as part of the existing
`check-fixture-contracts` gate. The same validator rejects missing or unknown
case tiers, rejects pinned-external metadata on `pure` cases, and rejects
`pinned_external` cases that lack exact repo/command/commit/patch and budget
metadata. Pinned external cases do not need checked-in golden output; their
semantic assertions are enforced by opt-in execution against the current binary.

## Non-Goals

- Does NOT unify per-language matcher functions; each language keeps its own
  taxonomy.
- Does NOT run mutants. The default pure gate reads byte-pinned goldens; the
  opt-in pinned external lane runs the current RIPR binary against exact
  real-repo launch points.
- Does NOT re-classify any finding.
- Does NOT bump schema_version, crate version, or touch release workflows.
- Does NOT replace `goldens check`; composes with it.
- Static-language clean: gate output uses the conservative static vocabulary
  (`exposed`, `weakly_exposed`, `reachable_unrevealed`, `no_static_path`,
  `infection_unknown`, `propagation_unknown`, `static_unknown`) — all allowed
  vocabulary. The `*_unknown` classes appear only as named-limitation states
  (for example alongside `must_emit_limitation`), never as promoted classes.

## Acceptance Examples

### Gate passes (all charter members at expected class)

```
pass: all charter members at expected class; no clean-guard case lost its
findings; scope-guard cases kept report scope headers; no promoted case carries
exposed; all controls retain exposed
```

### Gate fails (dishonest re-bless detected)

```
FAIL: evidence promotion honesty case `py_token_substring`
(fixture `fixtures/python_adversarial_buffer_token`):
finding `probe:src_pack.py:python_preview:cfc61771` has classification `exposed`
but `must_remain_non_promoted` is true — dishonest re-bless detected;
revert the golden or remove this charter member
```

### Gate fails (control lost exposed)

```
FAIL: evidence promotion honesty control case `rust_strong_error_oracle_control`
(fixture `fixtures/strong_error_oracle`):
`expected_promoted` is true but no finding has classification `exposed` —
the gate has over-corrected or the fixture needs re-blessing
```

Typed `expected_partial_analysis` assertions require `analysis_complete: false`,
`partial_with_limitations`, and exactly one limitation matching the named kind,
producer stage, path, affected-item count and bounded-detail substring. A generic
preview-language advisory does not satisfy this assertion. This pins unsupported
private-member extraction without accepting a complete empty re-bless.

## Test Mapping

| Test | Spec control |
|---|---|
| `local_preflight_checks_unpublished_head_against_advertised_target` | The local proof preflight rejects a capture after the target advances and records the repaired composition |
| `pre_label_requires_exact_ordered_published_parents` | The published composition has the advertised target and PR head as its ordered parents |
| `published_composition_checks_all_reports_and_reasoned_pins` | The pre-label command accepts current reports and valid historical pins and refuses stale compositions, stale reports and malformed pins |
| `batch_binds_each_record_even_for_repeated_oids_and_embedded_newlines` | The Git batch reader checks each blob identity, type, size and terminator |
| `nested_private_corpus_rejects_lost_partial_outcome_despite_preview_advisory` | Typed partial outcome and limitation mutations fail despite the retained generic advisory |
| `partial_analysis_assertion_requires_every_identity_and_count_field` | Missing typed limitation identity or count is rejected |
| `cargo run -p xtask -- check-evidence-promotion-honesty` | End-to-end gate pass |
| Flip charter golden to `exposed` → gate fails naming it | Dishonest re-bless proof |
| Flip control golden to `weakly_exposed` → gate fails naming it | Over-correct guard proof |
| Flip named-limitation golden to zero findings -> gate fails naming `must_not_report_clean` | False-clean re-bless proof |
| Remove `schema_version`/`tool`/`mode`/`root`/`base` from a scope-guard golden -> gate fails naming `must_disclose_scope` | Scope-disclosure re-bless proof |
| Set `repair_packet_ready=true` in a named-limitation golden -> gate fails naming `must_not_emit_repair_packet` | False-delegation re-bless proof |
| Omit `tier` or use an unknown value -> gate fails naming the case | Corpus tier contract |
| Mark `tier: pinned_external` without repo/command/commit/patch/budgets -> gate fails naming missing metadata | Real-repo pinning contract |
| Complete `tier: pinned_external` metadata with an exact repo, command template, 40-hex commit, existing patch, and positive budgets -> validator accepts the case | External corpus contract |
| `cargo xtask check-evidence-promotion-honesty --pinned-external --clone --case rust_semver_matches_greater_external_limitation` | First real-repo launch point executes and enforces semver limitation expectations |
| `target/ripr/reports/corpus-summary.{json,md}` exists after the gate | Corpus result envelope projection |
| `evidence_promotion_corpus_summary_report_writes_pure_and_not_run_external_cases` | Pure run reports passing pure cases and visible not-run pinned external cases with exact launch metadata |
| `evidence_promotion_pinned_external_report_projects_launch_metadata` | Pinned-external detail report projects repo, commit, patch, command, and budget metadata into JSON and Markdown |
| `evidence_promotion_corpus_summary_reports_pinned_external_setup_failure` | Malformed pinned-external setup metadata still writes the corpus summary with `setup_failure` instead of exiting before the envelope exists |
| `evidence_promotion_corpus_summary_classifies_failure_kinds` | Summary envelope distinguishes golden drift, setup, budget, unexpected-limitation, and unexpected-promotion failures |
| `evidence_promotion_honesty_pass_report_names_clean_guard` | Pass report names the false-clean guard invariant |
| `evidence_promotion_honesty_rejects_duplicate_keys_in_case_object` | Corpus load fails closed on duplicate object keys (spliced case pin loss) |
| `evidence_promotion_honesty_rejects_missing_unknown_and_impure_tiers` | Validator rejects missing/unknown tiers and external metadata on pure cases |
| `evidence_promotion_honesty_rejects_incomplete_pinned_external_tier` | Validator rejects branch-floating or budgetless external cases |
| `evidence_promotion_honesty_accepts_complete_pinned_external_tier` | Validator accepts complete pinned external metadata |
| `evidence_promotion_honesty_accepts_typed_assertion_vocabulary` | Validator accepts typed semantic assertions as the canonical corpus contract |
| `evidence_promotion_honesty_rejects_unknown_assertion_type` | Validator fails closed on an unknown typed assertion |
| `evidence_promotion_semantic_assertions_reject_projection_drift` | Shared assertion evaluator rejects verify-command, receipt-command, packet, limitation, and completeness drift |
| `evidence_promotion_semantic_assertions_accept_expected_changed_rust_files` | Shared assertion evaluator accepts an exact changed Rust file count and rejects missing count data |
| `evidence_promotion_semantic_assertions_reject_human_missing_verify_command_projection` | Shared assertion evaluator rejects fixture human output that hides a JSON-backed verify command |
| `evidence_promotion_semantic_assertions_reject_human_invented_verify_command` | Shared assertion evaluator rejects fixture human output that invents a verify command when JSON has none |
| `evidence_promotion_semantic_assertions_reject_human_invented_receipt_command` | Shared assertion evaluator rejects fixture human output that invents a receipt command when JSON has none |
| `evidence_promotion_semantic_assertions_accept_unavailable_human_receipt_status` | Shared assertion evaluator treats an unavailable receipt status as a non-command disclosure |
| `evidence_promotion_semantic_assertions_reject_missing_receipt_command` | Shared assertion evaluator rejects a packet contract that lacks a receipt command |
| `evidence_promotion_semantic_assertions_reject_missing_repair_packet_detail` | Shared assertion evaluator rejects a packet-ready report missing target/evidence detail |
| `evidence_promotion_semantic_assertions_reject_wrong_repair_packet_detail` | Shared assertion evaluator rejects a packet-ready report whose target test or verify command drifts from the corpus contract |
| `evidence_promotion_semantic_assertions_reject_human_missing_repair_packet_detail` | Shared assertion evaluator rejects a fixture human golden that drops repair-packet handoff detail |
| `evidence_promotion_semantic_assertions_reject_human_contradictory_packet_messaging` | Shared assertion evaluator rejects fixture human output that keeps blocked/not-actionable packet messaging for a packet-ready finding |
| `evidence_promotion_semantic_assertions_accept_human_complete_packet_messaging` | Shared assertion evaluator accepts fixture human output that projects complete packet messaging without blocked/not-actionable language |
| `evidence_promotion_semantic_assertions_accept_human_mixed_packet_and_blocked_messaging` | Shared assertion evaluator accepts a mixed fixture whose packet-ready section is clean while a separate non-actionable finding section remains blocked |
| `evidence_promotion_semantic_assertions_reject_oracle_drift` | Shared assertion evaluator rejects a report whose oracle kind or strength drifts from `expected_oracle` |
| `evidence_promotion_semantic_assertions_accept_human_oracle_projection` | Shared assertion evaluator accepts fixture human output that projects the expected oracle kind and strength |
| `evidence_promotion_semantic_assertions_reject_human_missing_oracle_projection` | Shared assertion evaluator rejects a fixture human golden that drops oracle kind or strength projection |
| `evidence_promotion_semantic_assertions_reject_missing_human_oracle_golden` | Shared assertion evaluator rejects a fixture-backed oracle assertion with no `expected/human.txt` |
| `evidence_promotion_human_oracle_line_matches_normalized_projection` | Shared assertion evaluator accepts normalized human oracle projection formats without treating kind-only prose as strength evidence |
| `evidence_promotion_semantic_assertions_reject_human_missing_class_projection` | Shared assertion evaluator rejects a fixture human golden that drops the expected exposure classification |
| `evidence_promotion_semantic_assertions_reject_missing_human_class_golden` | Shared assertion evaluator rejects a fixture-backed class assertion with no `expected/human.txt` |
| `evidence_promotion_human_class_line_matches_exact_class_token` | Shared assertion evaluator uses exact class-token matching so `exposed` does not match `weakly_exposed` |
| `evidence_promotion_semantic_assertions_reject_no_tests_claim_with_witness` | Shared assertion evaluator rejects a witnessed limitation that still claims `No tests were found` |
| `evidence_promotion_semantic_assertions_reject_human_missing_witness_projection` | Shared assertion evaluator rejects a fixture human golden that drops the witnessed `Where to look` projection |
| `evidence_promotion_semantic_assertions_reject_human_mismatched_witness_projection` | Shared assertion evaluator rejects a fixture human golden that keeps a stale witness line |
| `evidence_promotion_semantic_assertions_reject_missing_human_witness_golden` | Shared assertion evaluator rejects a fixture-backed witnessed case with no `expected/human.txt` |
| `evidence_promotion_semantic_assertions_reject_human_no_tests_claim_with_witness` | Shared assertion evaluator rejects a fixture human golden that still claims `No tests were found` |
| `evidence_promotion_semantic_assertions_reject_missing_limitation_detail` | Shared assertion evaluator rejects a static limitation that omits last-edge, unresolved-edge, route, or non-claim evidence |
| `evidence_promotion_semantic_assertions_reject_human_missing_limitation_detail` | Shared assertion evaluator rejects a fixture human golden that drops the `Limitation detail` projection |
| `evidence_promotion_semantic_assertions_accept_limitation_detail_projection` | Shared assertion evaluator accepts matching JSON evidence and human limitation detail |
| `evidence_promotion_semantic_assertions_reject_wrong_limitation_detail` | Shared assertion evaluator rejects a static limitation whose last edge, unresolved edge, or non-claim does not match the expected corpus detail |
| `evidence_promotion_semantic_assertions_reject_wrong_limitation_route` | Shared assertion evaluator rejects a static limitation whose analyzer route does not match the expected corpus route |
| `evidence_promotion_semantic_assertions_accept_scope_limited_empty_results` | Shared assertion evaluator treats no-scope and unanalyzed-worktree disclosures as non-clean empty results |
| `evidence_promotion_semantic_assertions_reject_false_unanalyzed_worktree_disclosure` | Shared assertion evaluator rejects reports that claim an explicitly analyzed working-tree draft was excluded |
| `evidence_promotion_semantic_assertions_reject_false_no_scope_disclosure` | Shared assertion evaluator rejects reports that claim an explicit analysis scope and a no-scope disclosure at once |
| `evidence_promotion_semantic_assertions_reject_bare_empty_false_clean` | Shared assertion evaluator rejects a bare empty result for `must_not_report_clean` |
| `evidence_promotion_pinned_external_semantics_accept_semver_limitation_shape` | Semantic assertion accepts the current semver limitation shape |
| `evidence_promotion_pinned_external_semantics_reject_false_clean_and_packet` | Semantic assertion rejects false clean, false promotion, missing witness, and false packet readiness |
| `evidence_promotion_honesty_rejects_missing_scope_for_scope_guard_case` | Validator rejects scope-guard cases without a report scope header |
| `evidence_promotion_honesty_rejects_packet_ready_limitation_case` | Validator rejects packet-ready delegation for opted-in limitation cases |
| `cargo xtask check-fixture-contracts` | Corpus structural validity |
| `cargo xtask check-command-catalog` | Command registration |
| `cargo xtask check-workflows` | CI registration |

## Implementation Mapping

| Component | Location |
|---|---|
| Local pre-push composition and report checks | `xtask/src/evidence_promotion/pre_label.rs::check_preflight_composition` |
| Pre-label composition and report checks | `xtask/src/evidence_promotion/pre_label.rs::check` |
| Corpus manifest | `fixtures/evidence-promotion-honesty-corpus/corpus.json` |
| First external patch | `fixtures/evidence-promotion-honesty-corpus/patches/semver-matches-greater.diff` |
| Gate implementation | `xtask/src/main.rs::check_evidence_promotion_honesty` |
| Corpus summary writer | `xtask/src/main.rs::write_evidence_promotion_corpus_summary_report` |
| Pinned external runner | `xtask/src/main.rs::run_evidence_promotion_pinned_external_cases` |
| Corpus validator | `xtask/src/main.rs::validate_evidence_promotion_honesty_corpus_at` |
| Manifest-only denylist | `xtask/src/main.rs::is_manifest_only_fixture_dir` |
| Command enum | `xtask/src/command.rs::XtaskCommand::CheckEvidencePromotionHonesty` |
| Command catalog | `xtask/src/command.rs::command_catalog` |
| Dispatch | `xtask/src/dispatch.rs` |
| CI routed | `.github/workflows/routed-rust.yml` |
| CI fast | `.github/workflows/ci.yml` |

## Later Amendment

RIPR-SPEC-0235 (2026-10-04) states the classification rules behind the
Perl corpus outcomes pinned here. On the same date a note was added under
the Perl regeneration command: on a clean checkout the command exits 2
with a NoScope error, so it must run with a non-empty diff against
`origin/main` until that defect is fixed.

## Metrics

- `evidence_promotion_honesty_charter_members`: count of `must_not_promote` cases in corpus
- `evidence_promotion_honesty_control_cases`: count of `must_promote` cases in corpus

## Sink identity and returned-text changes (#12010)

`rust_binding_status_wrong_owner_observer` rejects strong exposure from an
oracle on a nearby status rather than the changed binding decision.
`rust_catalog_description_structural_oracle` rejects strong exposure for a
wording change when the oracle checks only structure and shares unchanged
tokens. Both controls are registered with `must_not_promote` and a maximum
`weakly_exposed` class.

Reveal keeps the selected oracle's identity, strength and observation
confirmation together. A test-level relation, including a direct or helper
owner call elsewhere in the test, cannot identify what a particular assertion
reads. An oracle must bind the owner result itself or carry an admitted
producer-bound return/effect witness; otherwise a `Yes` discriminator is capped
to `Weak`. Existing authenticated implicit observers retain their authority. Equal-strength ties prefer an identity-bound, confirmed
oracle regardless of order. For a ReturnValue probe with nonempty before-text,
plain lexical confirmation uses after-tokens absent from the before-text.
A returned struct literal with parser-established changed fields retains the
existing field-specific confirmation and overwrite refusals.
Association still uses all tokens, and a producer-bound value pin remains
authoritative. No-before-text probes retain the existing lexical behavior.

The paired controls in `classify/reveal/tests/sink_identity_tests.rs` exercise
proximity/direct/helper identity, reversed equal-strength ties, changed versus
shared return tokens, no-before-text compatibility and refusal to borrow a
weaker oracle's confirmation.

The parsed discarded-return control and workspace-analysis integration control
reject an unrelated exact string assertion after a discarded owner call.
Direct and let-bound owner-result assertions remain positive controls, including
both assertion orders beside the unrelated oracle. These tests establish static
classification behavior, not native test execution or mutation adequacy.
