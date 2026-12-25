# RIPR-SPEC-0457: Tolerance-aware numerical discrimination in R and Julia

Status: proposed

Owner: product-analysis

Created: 2026-12-01

Linked issues: [#16598](https://github.com/EffortlessMetrics/ripr-swarm/issues/16598), #5532, #5560. The language contracts are [R](RIPR-SPEC-0401-r-preview-package-testthat-numerical-data-boundaries.md) and [Julia](RIPR-SPEC-0405-julia-preview-package-dispatch-test-numerical-array-native-boundaries.md).

Support-tier impact: None. See [support tiers](../status/SUPPORT_TIERS.md).

Policy impact: spec registration and verdict-corpus scope declarations.

## Problem

An assertion can observe the right output and still accept both the intended and changed results. A tolerance can hide a scalar error. A matrix can have the expected dimensions with every element in the wrong position. Crediting either assertion requires identifying precisely what the changed behavior asks the test to distinguish.

## Behavior

For one active test, bind the changed owner, input, sink and specific observation (including field, coordinate, binding and time of observation when relevant). Retain the expected reference, intended result, proposed alternative, comparison operation and its effective semantics. Credit discrimination on an axis only when the intended observation satisfies the assertion and the alternative would fail it. If both satisfy it, retain the observer and give the row the specific miss. An already failing baseline or unresolved comparison supplies no positive discriminator. A test with an earlier unresolved relation, activation, propagation or observation edge keeps that edge.

For an approximate assertion, retain the actual and reference operands, tolerance source (explicit, resolved default or unknown), absolute and relative terms, scale, strict or inclusive boundary, and any rounding, reduction, norm or special-value policy that affects this row. Apply the resolved comparator to each observation against its reference. The distance *between* the two observations alone does not decide discrimination. A printed epsilon, a helper name or the word “equal” cannot supply missing semantics. A known default is usable only with its applicable framework/version, operand domain and comparison method. When a missing parameter could change the answer, retain a typed limitation and the missing discriminator.

An exact assertion uses its operator's actual equality and coercion rules. For example, an integer count, Boolean, string label or categorical level can have an exact discriminator. Numeric equality on equal integer and floating values may accept a type change. A level label alone cannot establish the full ordering of a factor's levels. A floating comparison with a tolerance is a bounded observation even when the reference happens to be an integer.

For collections, identify every axis the test observes and the axes the change requires. Distinguish dimensions, axis indices or labels, order, individual or aggregated values, type/class, attributes, and missingness at named positions. For stateful changes, distinguish a post-call value on the original object, object identity, and propagation of a write through a particular alias. A composite oracle may carry multiple facts. Each needs its own subject and comparison, and credit for one leaves any unresolved requirement visible. Never combine a call in one test with an assertion or an alias from another.

### Existing witness and conformance owners

The [language projection](../../crates/ripr/src/analysis/witness/language_projection.rs) takes producer facts into `LanguageWitnessProjectionV1`. Reuse its required, observed and missing discriminator identities, related-test rows, stage evidence, earliest unresolved edge and limitations. Keep language-specific comparator provenance in the native extension envelope. In particular, a `RelatedTestRowWitness` carries its assessment, oracle kind and strength. Record on that test why the observed quantity accepts both values, why the axis misses, or which fact prevents judgment. The reason phrases below describe proposed evidence, without adding public [related-test miss](../../crates/ripr-contract/src/domain/probe.rs) variants. An unknown comparator, unresolved alias or solver result is an analysis limitation, while a known inclusive bound accepting both values is an established miss.

The [current verdict case schema](../../xtask/src/reports/verdict_corpus.rs) separates the anchored edit and subject, independent truth, acceptable verdicts, optional expected oracle and labeling observation. Its runtime-truth records require execution evidence. These examples are source-reasoned propositions. Under the [federated conformance proposal](https://github.com/EffortlessMetrics/ripr-swarm/issues/6314), they belong to synthetic mechanics or framework idioms with their own case, control role and independent judgment. A future analyzer observation must bind to its own producer/input and be compared to that judgment. The shared witness, a golden, and a scope declaration cannot label independent truth.

## Required Evidence

A reviewer must be able to change one bound, coordinate, type, missing position or alias relationship and recover the specified change in the row assessment. A future implementation must pair each credited row with its hard negative and retain opaque controls. Preserve what was observed and identify the earliest missing fact on the same test.

## Non-Goals

The contract defines static evidence for a named alternative. Solver convergence, floating-point stability, runtime behavior, mutation adequacy and language support require their own evidence. Adapter implementations, public verdict changes and executable corpus enrollment are outside this proposal.

## Acceptance Examples

- example `composite-row`: A 2-by-2 data frame with a changed score still satisfies its dimensions and names assertions. The scalar score row carries its own tolerance.
- example `inclusive-bound`: At reference 8 and absolute tolerance 0.5, results of 8.5 and 8.75 fall on opposite sides of the inclusive bound.
- example `view-or-copy`: A write through the first position of a Julia view reaches its parent. The same write to a detached copy leaves the parent at 1.

### Scalar boundaries

Assume finite primitive scalar values, an established active observation of the changed return, and exact binary fractions in these controls. Each cell gives the **alternative** with the reference and the intended result held fixed.

| Assertion on result `x` | Intended result | Alternative and expected row assessment |
| --- | --- | --- |
| R `expect_true(abs(x - 8) <= 0.5)` | 8 | 8.25 (inside) and 8.5 (on the inclusive bound) both pass, so the row misses. 8.75 fails, so it discriminates that alternative. |
| Julia `@test isapprox(x, 8.0; atol=0.5, rtol=0)` on Float64 | 8.0 | 7.75 and 7.5 pass. 7.25 fails. This is bounded value evidence. |
| R `expect_true(abs(x - 8) < 0.5)` | 8.25 | 8.5 fails at the strict boundary even though the edit moves the value by only 0.25. Under the inclusive predicate in the first row, both pass. |
| Julia `@test abs(x - 8.0) <= 0.0625 * abs(8.0)` | 8.0 | 8.5 passes, 8.75 fails. At a reference of 16.0 with the same reference-scaled rule and intended 16.0, 16.75 passes. The formula belongs to this assertion. |
| R `expect_identical(x, 3L)` or Julia `@test x == 3` | integer 3 | Returning integer 4 fails. Checking an unrelated counter still equal to 3 supplies no aligned observation. Julia numeric equality admits `3.0` for the same value. |
| R `expect_equal(x, 8, tolerance = tol())` or Julia `@test isapprox(x, 8.0; atol=t, rtol=0)` | 8 | For 8.25, an unresolved effective bound prevents judgment. Record the observed quantity, unknown bound and reason. The same rule applies when a default matters and its semantics are unavailable. |
| R `expect_true(close_enough(x, 8))` or Julia `@test close_enough(x, 8)` | 8 | If the helper or dispatched method is opaque, its name supplies neither a bound nor equality semantics. Even 80 is an unknown outcome. |

If the only fact is “the solver returned a vector” and the alternative's value at the observed coordinate is unresolved, a literal bound of 0.5 still leaves numerical behavior unknown. Array norms, recycling, NaN, infinities and missing sentinels each need applicable comparator semantics before using scalar reasoning.

### Independent collection axes

Each positive below assumes the stated intended value satisfies the assertion. The last column changes one other property while preserving that assertion, or names the unresolved relationship.

| Assertion and intended observation | Change it discriminates | Change it misses or leaves unknown |
| --- | --- | --- |
| R `expect_length(v, 2L)` on `c(4L, 7L)` | Drop the second element. | Swap the two elements. |
| R `expect_identical(dim(m), c(2L, 3L))` on a 2-by-3 matrix | Reshape its six entries to 3-by-2. | Replace the first entry with 99. |
| R `expect_identical(dim(df), c(2L, 2L))` and `expect_identical(names(df), c("id", "score"))` | Dropping a row fails the first assertion. Reordering columns fails the second. | Changing a score with dimensions and column order intact passes both. |
| R `expect_identical(df$id, c("a", "b"))` | Permute rows with distinct IDs. | Change only the score associated with `"a"`. |
| R `expect_identical(class(f), "factor")` and `expect_identical(levels(f), c("low", "high"))` | Converting the factor to character fails the class check. Reversing levels while preserving labels fails the attribute check. | Swapping two observations with class and levels intact passes both. |
| R `expect_identical(is.na(v), c(FALSE, TRUE))` | Move the sole missing value to the first position. | Change a present value, or replace numeric NA with NaN where both satisfy `is.na`. |
| Julia `@test size(A) == (2, 3)` and `@test first(axes(A, 1)) == 1` | Reshaping to 3-by-2 fails the first. Shifting the first index to zero with sizes unchanged fails the second on an array with known axes semantics. | Swapping unequal entries with the same sizes and axes passes both. |
| Julia `@test collect(v) == [4, 7]` and `@test eltype(v) === Int` for a plain integer vector | Reordering fails the value sequence check. Returning `[4.0, 7.0]` fails the element type check. | The sequence comparison alone accepts those floats. The type check alone accepts the reordered integers. |
| Julia `@test ismissing(v[2])` with `v = [1, missing]` | Replace the second entry with a present value. | Change the first entry only. |
| Julia retains `A = [1, 2]`, calls `update!(A)`, then checks `@test A[1] == 9` | Returning a modified copy while leaving the input untouched fails the check on the original. | Changing only the second element passes the first-element check. A value check on the returned copy alone leaves input mutation unresolved. |
| Julia makes `B = window(A)` for `A = [1, 2]`, writes `B[1] = 9`, then checks `@test A[1] == 9`. The intended window is a view of the first element. | Returning a detached copy with the same initial contents fails the original-object check. | Comparing initial contents alone accepts both. Without the binding or coordinate linking that write to the observed read, record an unresolved alias. |

For the same R data-frame score edit, a related dimensions-only test should say “observes dimensions; score value missing.” A separate score test may say “observes the score; both values within tolerance.” Those are two distinct misses even if a third test actually pins that score.

## Test Mapping

Planned tests:

- `r_scalar_bound_and_strict_boundary` and `julia_scalar_absolute_and_relative_bounds` will vary the comparator while holding the subject fixed.
- `numerical_unknown_bound_helper_and_solver` will distinguish a known miss from an unresolved comparison.
- `r_table_shape_order_class_levels_and_na_mask` and `julia_array_axes_order_eltype_and_missing` will vary independent axes.
- `julia_original_binding_and_view_write` will pair a view with an initially equal detached copy.
- `numerical_related_rows_do_not_pool_evidence` will preserve the two score-test misses independently.

## Implementation Mapping

R #6171 under #5855 and Julia #6189 under #5868 own the planned numerical producers. They can consume this rule through #5532 and contribute independently judged controls under #5560. Read the examples alongside the [shared witness contract](RIPR-SPEC-0204-shared-behavior-evidence-witness.md).

## Metrics

`spec_contract_registered` tracks registration of the proposed contract. Executed R and Julia case counts and discrimination rates require future named cohorts with retained observations and denominators.
