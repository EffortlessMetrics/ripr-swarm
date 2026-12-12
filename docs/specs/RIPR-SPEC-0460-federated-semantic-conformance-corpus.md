# RIPR-SPEC-0460: Federated semantic conformance corpus

Status: proposed

## Problem

A checked-in analyzer result records what a build said. To find a wrong owner,
an unearned oracle, or an overstated support claim, a reviewer also needs a
judgment made independently of that build. A small synthetic case can isolate
an error precisely. A pinned project can show it occurs in a real repository.
The two observations answer different questions.

## Behavior

A language programme owns its packs, fixtures, source references and reviewed
judgments. One internal evaluation model defines the meaning of their fields,
identities and comparisons across languages. A pack extends the corpus by
registering cases against concepts and the existing language and framework
identifiers. Adding a pack requires neither a public schema nor a new evaluator.

### Records and authority

Each V1 record carries a schema version, a typed identifier and explicit
versioned references. Authored records reject unknown fields, duplicate logical
IDs and references to the wrong kind or generation. Derived totals are computed
from member IDs. Authors cannot supply them.

| Record | Responsible party | Contents and rule |
| --- | --- | --- |
| `ConformanceConceptV1` | Shared semantic registry | Stable concept ID and generation, semantic dimension, applicable control roles, applicability reasons and any named composition rule. |
| `ConformancePackV1` | Language or cross-language pack owner | Pack ID, owner, language and framework profiles, concept references and case references. |
| `ConformanceCaseV1` | Pack owner | Case ID, family and role, subject class, fixture or repository provenance and row-level subject anchors. |
| `SemanticPropositionV1` | Independent adjudicator | Case row, concept and dimension, owner/test/observable anchors as applicable, state, strength, limiting reason and evidence references. |
| `SemanticJudgmentV1` | Independent adjudicator | Case and judgment generation, reviewer or retained adjudication, proof class, propositions, basis and predecessor when corrected. |
| `AnalyzerObservationV1` | Existing product authorities via an observation adapter | Case, exact analyzed source and product revision, witness generation, scope/completeness and raw artifact references alongside the normalized rows. |
| `ConformanceEvidenceRefV1` | Producer of the referenced artifact | Kind, producer and revision, repository-relative location or pinned external provenance, content digest and applicable row or symbol. The kind determines where the reference may be used. |
| `ConformanceEvaluationPolicyV1` | Corpus governance | Versioned comparison rules, compatibility requirements and the conditions under which a scoped allowance applies. |
| `ConformanceCohortV1` | Corpus governance | Frozen generation with explicit selected case IDs, case/provenance generations, strata, selection rule and execution tier. Selection precedes observations. |
| `ConformanceEvaluationV1` | Shared evaluation tooling | Binds one judgment, observation, cohort and policy by generation. Records per-proposition comparisons, coverage limits and allowance references separately. |
| `ConformanceReportV1` | Shared report projection | One normalized collection of evaluated and unresolved rows with exact member IDs. Both JSON and Markdown derive from that collection. |

### What a row can establish

`subject_class` is one of `synthetic_mechanics`, `framework_idiom`,
`real_repository`, `polyglot_boundary` or `historical_regression`.
`proof_class` independently identifies `language_semantics`,
`framework_contract`, `direct_source_reasoning`, `independent_adjudication`,
`runtime_test_observation`, `mutation_observation`, `combined` or
`not_measurable`. A combined judgment names every basis and its contribution.
A real-repository case still needs a judgment. A successful execution can
support a proposition only within its recorded inputs, observable and scope.

Record applicable propositions for owner identity, relation/reach,
registration and activation, propagation, observation and oracle alignment,
discrimination, limitation, classification/actionability, repair target,
verification route, completeness and cross-language edge. Each proposition
uses `established`, `refuted`, `unknown` or `not_applicable` and an independent
strength of `exact`, `bounded`, `conservative`, `candidate` or `opaque`. A
limitation or inapplicability names its reason. The absence of an authored
judgment is `unjudged`. Unsupported product capability remains an observation
limit even when the semantic proposition is applicable.

Subject identity binds the case, semantic dimension and stable row anchors.
Two tests attached to one finding cannot exchange activation, assertions,
sinks or discriminator evidence. Composition requires a named concept rule,
the identified participating rows and evidence for the relation the rule
requires. A joined result retains all contributing row IDs.

A concept declares which of these family controls apply: `canonical_positive`,
`equivalent_expression`, `weaker_form`, `relation_only`, `activation_only`,
`observation_only`, `wrong_owner`, `wrong_sink`, `split_witness`,
`opaque_or_unknown`, `not_applicable_with_reason`. A missing applicable role
stays visible under its concept, family and stratum. An inapplicable role has a
reason and supplies no covered member. A frozen cohort retains missing,
unsupported, stale and unjudged members. Completion requires every selected
member to satisfy the stated policy. An empty denominator is `not_measurable`.

### Identity, history and interpretation

Portable identity normalizes typed records, repository-relative paths and
set-like rows ordered by stable IDs before digesting them. It excludes checkout
roots, timestamps, process IDs, enumeration order and display prose. Ordered
semantic relations retain their order. Changing a governed source byte changes
its concrete provenance digest even when its normalized proposition is
equivalent. A source reference retains its exact file bytes or an immutable
revision, path and digest. Runtime and mutation references additionally bind
the route, inputs, result and retained output. A product observation or
fixture golden may be linked as comparison context only. The loader rejects
product artifacts in truth-reference fields, including judgments that also
cite valid independent evidence.

Track separate generations for schema, concept, policy, product
witness/observation, case judgment and cohort. Corrections append successors
with a reason and a typed predecessor; self-links, cycles and silent in-place
changes are invalid. An analyzer fix produces a new observation of the same
case. Correcting a judgment produces a new judgment generation. A source repin
produces a successor case revision and updating selected members produces a
successor cohort. Evaluations bind the exact versions they consumed. A change
to any bound input requires fresh evaluation for a current claim. Preserve the
previous evaluation, raw evidence and denominator, including unfavorable rows.

An allowance under #4154 names the exact case, proposition, reviewed mismatch
and scope. Comparison retains the observed disagreement and independently
records its governance disposition. A #5173 verification outcome may be cited
by evidence reference. Its cases, successes and failures stay in the
verification corpus denominator.

## Required Evidence

A reviewed judgment points to an independent source, framework contract,
retained adjudication or witnessed execution appropriate to its proposition.
An observation points to the exact product artifacts, input provenance and
scope. An evaluation exposes both and the policy generation that compared them.
Reports retain unjudged rows, missing controls, severe disagreements and exact
cohort members alongside any aggregate. A Markdown status must be reproducible
from its corresponding machine row.

## Non-Goals

This specification defines the internal evaluation contract. Fixture migration,
population, evaluator implementation, execution, CI admission and support or
release decisions have their own work items. Existing production APIs and the
fixture execution route retain their owners.

## Acceptance Examples

<a id="intent-negative-output-as-truth"></a>

A case cites only the current analyzer JSON as its truth basis. Reject the judgment reference and leave the case unjudged.

<a id="intent-negative-golden-rebless"></a>

Reblessing a changed renderer fixture produces new observed bytes. The independent proposition and judgment generation stay fixed.

<a id="intent-positive-successor-observations"></a>

Two analyzer revisions disagree on the same case. Bind both observations to the same case, preserve the first comparison and evaluate the second with its own product revision.

<a id="intent-negative-synthetic-substitution"></a>

A synthetic case shares the same language, concept and proof class as a missing selected real-repository case. List the missing case in the real-repository stratum.

<a id="intent-negative-missing-judgment"></a>

A selected case has a passing product observation and no authored judgment. Its comparison remains unjudged.

<a id="intent-not-applicable-absent-boundary"></a>

A single-language fixture has no cross-language edge by construction. Record that reason on the inapplicable proposition. A real two-language fixture whose adapter lacks edge support retains an applicable proposition and an unsupported observation.

<a id="intent-negative-partial-run"></a>

A run produces observations for 9 of 10 frozen case IDs. List the tenth ID and mark the cohort incomplete even if all nine comparisons agree.

<a id="intent-negative-stronger-markdown"></a>

A machine row says unknown after an opaque call. Markdown must preserve that limit even when an allowance applies.

<a id="intent-positive-portable-identity"></a>

Reorder two independently keyed rows and relocate the checkout. Their portable digests and case IDs remain equal. Editing a governed fixture byte changes its provenance digest.

<a id="intent-non-claim-verification-denominator"></a>

A matching verification-plan result links to a #5173 case. Keep its reference and its outcome out of this cohort's counts.

<a id="intent-negative-split-witness"></a>

One test reaches the owner and a different test asserts an unrelated sink. Keep the reach and observation on their own rows; the combined discriminator stays unresolved.

<a id="intent-positive-judgment-correction"></a>

An independent reviewer corrects a sink attribution. Preserve the prior judgment, issue a successor and recompute under its new generation. Replaying the earlier evaluation still selects the old judgment.

## Test Mapping

Planned tests:

- `authored_truth_rejects_analyzer_artifacts` and `portable_identity_survives_relocation_and_reordering` under #6315.
- `frozen_cohort_retains_missing_control_members` and `coverage_markdown_preserves_unresolved_rows` under #6316.
- `evaluation_preserves_row_local_evidence_and_prior_judgments` under #6319.

## Implementation Mapping

The proposed strict loader and identity rules belong to #6315. Coverage and
frozen selection belong to #6316. Contributor scaffolding (#6335) creates
candidates for review. Existing fixture execution supplies observations under
#6317; #6318 projects product artifacts and #6319 compares them.

Product sources remain the capability ledger (#5531), behavior witness
(#5532), project and test-environment facts (#5541), activation and oracle
eligibility (#5542), per-language completeness (#5546) and cross-language
edges (#5559). An unavailable authority leaves the corresponding observation
unresolved. The #6312 inventory classifies existing evidence before adoption.
The evaluation model belongs in repository tooling and consumes the shipped
classifier, language profiles, runner and verification planner.

## Metrics

Report control coverage and comparison dispositions with exact member IDs,
stratified by concept, family role, language/framework, subject class, proof
class and cohort generation. Designed-case counts describe their family.
Real-repository rates require the frozen selection rule, provenance and exact
denominator. Preserve inconclusive members and individually identifiable severe
disagreements in each projection.
