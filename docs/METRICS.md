# Metrics

`ripr` metrics exist to track whether static findings are becoming more useful,
more truthful, and less noisy. They are not vanity counters.

Capability status is sourced from `metrics/capabilities.toml`, summarized in
[Capability matrix](CAPABILITY_MATRIX.md), and reported with
`cargo xtask metrics`. This file defines the metric categories and how to
interpret them.

## North Star

The primary product metric is:

```text
time from changed behavior to useful targeted test intent
```

A useful targeted test intent names:

- the changed behavior
- the missing or weak discriminator
- related existing tests, if any
- missing activation values, if relevant
- suggested oracle shape
- stop reasons for unknowns

## Release ladder

Question: what must be true before a release is installable, reliable, useful,
or something people would not want to be without? Each level adds a numeric bar
and the instrument that measures it. A level is met only when every row meets
its bar on the released build. A bar without a working instrument is
`not_established`, not met.

**Status of the bars.** The numbers below are working defaults, set 2026-11-04
as operating targets. The owner has not yet confirmed them as the product bar.
Change them here, in one place, when the owner rules.

The install bar was split on 2026-11-08. A `cargo install` source build of
0.10.0 took 199 to 729 s on macos-15-intel across four runs, and 0.11 has much
more source. The macOS x86_64 release archive installed in 1.6 s. This ladder never
authorizes a release: scope, candidate, ship and publication stay with the
owner under [the release transaction](RELEASE_TRANSACTION.md) and
[#12830](https://github.com/EffortlessMetrics/ripr-swarm/issues/12830).

| Level | Meaning | Criterion (working default) | Instrument |
| --- | --- | --- | --- |
| R0 installable and honest | A new user installs it, gets a first result, and is not misled. | False verdict rate at most 1% (stricter than the 5% public-proof ceiling in [PUBLIC_PROOF](PUBLIC_PROOF.md)). | Verdict corpus (`cargo xtask verdict-corpus check`); registry install time (not first result) and channel coverage: `cargo xtask install-receipt --check` over `metrics/install/receipt.json`. |
| | | Install to first useful result at most 300 s on Linux, macOS and Windows for every shipped prebuilt channel (release archive, npm and PyPI wheels where shipped, and `cargo binstall` once a release carries its metadata), and a `cargo install` source build at most 900 s, judged on the median of at least 3 runs per platform. Verified against the published version. | `first_run` board; on-demand published-install matrix ([#12938](https://github.com/EffortlessMetrics/ripr-swarm/pull/12938)). |
| | | No crash, hang or silent clean result on messy repositories. | Robustness corpus ([#11524](https://github.com/EffortlessMetrics/ripr-swarm/issues/11524), [#12924](https://github.com/EffortlessMetrics/ripr-swarm/issues/12924)). |
| R1 reliable | Same answer on every surface, fast and small enough to leave on. | Warm `ripr check` p50 under 1 s and p95 under 3 s up to about 1,000 Rust files. | `cargo xtask dx-scoreboard`: `speed.warm_check_p50_ms` and `speed.warm_check_p95_ms` (nearest rank over `--samples`, default 3; p95 is the maximum below 20 samples). |
| | | Peak memory under 150 MB for 100 to 800 Rust files, under 512 MB for 3,000-file Python/TypeScript repositories, hard cap 1 GiB. | `dx-scoreboard` `speed.warm_check_peak_rss_mb` (maximum over the warm samples), held per `[[size_tier]]` ceiling in `scoreboards.toml`. |
| | | Zero contradictory refusals for one item across CLI, LSP, MCP and agent output. | The manual consistency matrix, until an automated check exists ([#10712](https://github.com/EffortlessMetrics/ripr-swarm/issues/10712)). |
| | | The classification and fail-closed core is proved on every pull request (target; the lane is advisory today). | Kani lane (`cargo xtask kani`), required ([#12904](https://github.com/EffortlessMetrics/ripr-swarm/issues/12904)). |
| | | Flake rate under 1% on required lanes. | Test-analytics flake ledger. |
| R2 useful | People and agents finish the loop: gap, repair, verified. | Repair starts on at least 80% of gaps `check` reports. | `cargo xtask repair-start-page --ripr <binary>` (on-demand `Outcome Page` lane; dated receipts `repair-start-<date>.json`; per language on the pinned small-diff set, [#12903](https://github.com/EffortlessMetrics/ripr-swarm/issues/12903)). The instrument reports both the gaps-only rate (cases whose top next action is `inspect_details`) and the raw cohort rate over all cases, with each case classified (`already_gripped`, `terminal_no_action`, `honest_abstention`, `true_failure`, and the other classes) so exclusions are never silent; the per-language `floor_starts` gate remains a raw-cohort regression floor, not this 80% bar. Real-repository repair start (click, the TypeScript set) has no checked-in instrument yet. |
| | | Precision of "discriminator" claims at least 97% against real mutants, published by language and operator. | `cargo xtask mutation-spot-check`; receipt `metrics/public-proof/mutation-spot-check.json` ([#12900](https://github.com/EffortlessMetrics/ripr-swarm/issues/12900)). |
| | | Recall of runtime survivors flagged as a gap or an honest unknown at least 80%, published by language. | `cargo xtask mutation-spot-check`, same receipt (`recall_of_missed`; [#12901](https://github.com/EffortlessMetrics/ripr-swarm/issues/12901)). |
| | | Every emitted verdict class has locked-in goldens per language; classes an adapter never emits have enforceable non-emission evidence instead (see the full-coverage definition). | Lock-in matrix ([#12922](https://github.com/EffortlessMetrics/ripr-swarm/issues/12922)). |
| R3 critical | Nobody wants to be without it. | Agents with ripr beat agents without it by a statistically clear margin on a public task suite. | With/without cohort ([#12902](https://github.com/EffortlessMetrics/ripr-swarm/issues/12902)). |
| | | Under a Kani or Verus harness, a changed line gets a source-bound answer that tells a strong harness from a vacuous one. | FV cohort ([#10745](https://github.com/EffortlessMetrics/ripr-swarm/issues/10745)). |
| | | Installed users act on at least 30% of findings and suppress under 20%. | None: telemetry is an owner decision and is not started. |

### Languages and support tiers

Each language is placed on the ladder separately, and a support tier states the
lowest level a language must hold. A tier is promoted only when its level is met
for that language, using that language's own numbers. Passing a fixture or
adding a roadmap entry does not promote a tier.

| Support tier | Ladder level the language must hold |
| --- | --- |
| `scaffold`, `deferred`, `blocked` | None. |
| `preview` | R0, with static limits visible in the output. |
| `usable alpha` | R0 and R1. |
| `usable` | R0, R1 and R2. |
| `stable building block` | Fixture-backed inside its documented scope; the ladder does not apply. |

The bars apply per language, not to the product average. Unmeasured is not
met. Per-language "full coverage" (every emitted verdict class pinned by a
golden, a `must_not_promote` honesty control, and a mapped discriminating
test, with enforceable non-emission evidence for classes an adapter never
emits, on top of these ladder bars) is defined in
[Support Tiers](status/SUPPORT_TIERS.md#full-coverage-definition) and is
currently adopted for Rust, TypeScript, and Python.

### Position on 2026-11-04

Reported by the owning threads against main `b80ce950` unless a row names
another revision; the Recall row is re-derived against main `9b45bd6b` and the
Repair start row (2026-11-08) against main `321b6faf`. Checked-in instruments
reproduce recall (`cargo xtask mutation-spot-check`, receipt
`metrics/public-proof/mutation-spot-check.json`), install
(`cargo xtask install-receipt`) and repair start on the pinned small-diff set
(`cargo xtask repair-start-page`, dated nightly receipts). Real-repository
repair start and the latency figures
([#12947](https://github.com/EffortlessMetrics/ripr-swarm/issues/12947)) are not
yet reproduced by a checked-in instrument. Refresh with each new baseline.

| Row | Now | Bar | Met |
| --- | --- | --- | --- |
| False verdict rate | 0 of 846 (38% abstain) | 1% | yes |
| Robustness | 75 cases, no crash, hang or silent clean | hold | yes |
| First value, all channels | Receipt `metrics/install/receipt.json` (schema v2; runs 41902877159, 42481871664, 42481874498 and 42481881516; 2026-11-04 to 2026-11-08): the 0.10.0 release archive installs in at most 1.7 s on all 5 platforms (one sample each). The 0.10.0 `cargo install` source build's median is 93 to 334 s over 3 runs per platform, slowest macos-15-intel (729, 307 and 334 s), all under the 900 s bar. PyPI (0.11.0-alpha.1, 4 s) and npm (0.11.0-alpha.2, 3 s) work on Linux x86-64 only and the receipt marks them unavailable on the other 4 platforms; `cargo binstall` is a known gap until a release carries its metadata; VS Code and CI init are not tested. The receipt's `r0_install` is `not_established` for those gaps. Times come from the job logs: compile time for the source build, install time for the prebuilt channels (PyPI includes creating the virtual environment), not first useful result | prebuilt 300 s; source build 900 s median | no |
| Warm check latency (`speed.warm_check_p50_ms`, `speed.warm_check_p95_ms`) | about 31 s p50 on 3,280-file ripr-swarm after [#12985](https://github.com/EffortlessMetrics/ripr-swarm/pull/12985) (was 36 to 60 s; [#12947](https://github.com/EffortlessMetrics/ripr-swarm/issues/12947)); no p95 yet, earlier figures are single samples | p50 under 1 s, p95 under 3 s up to about 1,000 Rust files | no |
| Peak memory (`speed.warm_check_peak_rss_mb`) | about 0.9 GB on ripr-swarm after [#12999](https://github.com/EffortlessMetrics/ripr-swarm/pull/12999) (was 1.3 GB); 125 to 376 MB on pilots | 150 MB for 100 to 800 Rust files, 512 MB for 3,000-file Python/TypeScript, hard cap 1 GiB | no |
| Cross-surface contradictions | Manual matrix only; [#10712](https://github.com/EffortlessMetrics/ripr-swarm/issues/10712), #10718, #10720 open | 0 | no |
| Kani on the core | 65 harnesses; classify and next_action proved; 5 refusal paths not; lane advisory | required | no |
| Flakes on required lanes | about 1.5% | under 1% | no |
| Repair start | Nightly `Outcome Page` receipt `repair-start-2026-11-08.json` in the `outcome-receipts` artifact of [run 42456267446](https://github.com/EffortlessMetrics/ripr-swarm/actions/runs/42456267446) (main `321b6faf`, scheduled runs 1-3 on 2026-11-06, 07 and 08 all green, no instrument failures): the raw cohort rate is 21 of 68 cases starting a repair (Rust 7 of 24, Python 7 of 22, TypeScript 7 of 22; 30.9%), while the gaps-only rate against the 80% bar is 6 of the 10 cases whose top next action is `inspect_details` (60.0%; a case count, as the receipt does not count gaps within a case, and that receipt gives no per-language gaps split), check p50 25.5 ms. Current receipts classify every case and report both rates per language; receipts without rows or actionable counts show the gaps-only rate as not measured. Those receipts predate the feature-branch harness fix; a local run of the fixed harness on main `59297bb7` reads Rust 8 of 24 (boundary-weak and error-variant-weak start, private-helper no longer starts on an unchanged line), with Python and TypeScript unchanged. Python and TypeScript start through `ripr agent repair --gap-id` because `ripr repair` refuses them. Real repositories (click 0 of 10, TypeScript 0 of 178) are owner-reported and not reproduced by a checked-in instrument | 80% | no |
| Precision | 96.8% (61 of 63) | 97% | no |
| Recall, strict (flagged ungripped) | 10.6% (34 of 322 runtime-missed); Rust only | 80% | no |
| Recall, flagged or honest unknown (ungripped, weakly_gripped, activation_unknown, opaque) | 58.7% (189 of 322: 34 + 0 + 151 + 4); Rust only, Python and TypeScript not established | 80% | no |
| Replaces cargo-mutants (`replacement_criterion.verdict`) | not_yet: precision (96.8%), flagged-or-unknown recall (58.7%) and scored coverage (28.3%) not met; time met on one crate (ripr 0.225 s vs full cargo-mutants 128 s on rust-hex, ratio 0.002); Python/TypeScript real-mutant agreement not established; Rust only | every thresholded criterion met, none not established. Precision and recall bars are the R2 rows above; scored coverage at least 50% (a majority of mutants get a scored verdict) and ripr time at most 10% of full cargo-mutants are agent-chosen | no |
| Agent lift, FV strength, retention | not measured | see R3 | not established |

Result: R0 is not yet met (first value across channels is unproven), and R1
and R2 are far from met. Rust is the strongest language; Python and TypeScript
fail the repair-start bar by a wide margin. The largest credibility gaps are
recall, repair follow-through outside Rust, and speed and memory on large
repositories.

## Capability Metrics

| Metric | Why it matters | Target direction |
| --- | --- | --- |
| Fixture pass rate | Guards behavior contracts. | Up |
| Golden output drift count | Shows intentional vs accidental output changes. | Down |
| Probe ownership precision | Prevents wrong related-test evidence. | Up |
| Oracle kind recognition rate | Shows how often assertions become usable facts. | Up |
| Strong-vs-weak oracle distinction rate | Tracks discriminator quality. | Up |
| Flow sink identification rate | Shows propagation evidence quality. | Up |
| Activation value extraction rate | Tracks boundary and input modeling progress. | Up |
| Unknowns with stop reasons | Keeps static limits explicit. | Up to 100% |
| Static runtime by mode | Protects editor and CI latency. | Down or bounded |
| LSP diagnostic refresh latency | Protects live feedback. | Down |

## Quality Metrics

| Metric | Why it matters | Target direction |
| --- | --- | --- |
| Findings acted on | Measures developer trust. | Up |
| Suppression rate by rule | Identifies noisy rules. | Down after config improves |
| Reopened or reverted findings | Catches misleading guidance. | Down |
| False-positive rate of top findings | Protects trust. | Down |
| Survived-mutant recall after calibration | Tests whether static gaps predict real mutation outcomes. | Up |
| Top-N precision after calibration | Keeps reports useful. | Up |
| Verdict-corpus spec-example coverage | Share of in-scope numbered spec acceptance examples (minus waived) that a runtime-labeled case cites, so each specified verdict behavior can be measured (RIPR-SPEC-0219; `cargo xtask verdict-corpus check` gates its floor). | Up to 100% |
| Verdict-corpus oracle accuracy | Share of cases labeled with a spec-adopted related-test oracle (`expected_oracle`) where ripr reports the same kind and strength; scored apart from the verdict, which cannot see an oracle error that leaves the line verdict unchanged (RIPR-SPEC-0219; `verdict-corpus check` gates the match floor). | Up to 100% |
| Verdict-corpus oracle overclaim rate | Share of those labeled cases where ripr reports a stronger oracle than the spec adopts, the reading that grants unearned credit (RIPR-SPEC-0219; `verdict-corpus check` gates the overclaim ceiling). | Down to 0 |

## Engineering Metrics

| Metric | Why it matters | Target direction |
| --- | --- | --- |
| `panic` / `unwrap` / `expect` count in production code | Enforces fallible, user-facing behavior. | Down to 0 |
| `panic` / `unwrap` / `expect` count in tests | Keeps tests explicit and maintainable. | Down to 0 |
| CI duration | Protects contribution loop. | Bounded |
| Flaky test count | Protects trust in gates. | 0 |
| Public dependency count | Keeps install and maintenance risk low. | Justified |
| Production delta size | Helps distinguish risky code churn from support evidence. | Small and scoped |
| Evidence delta completeness | Shows whether specs, tests, docs, goldens, metrics, and ADRs support behavior. | Up |

## Developer-Experience Scoreboards

`cargo xtask dx-scoreboard` measures what a developer feels when reaching for
ripr: time to the first useful result, warm check latency and memory, the size
and install cost of the generated CI workflow, false-clean and
self-contradicting output, and whether printed commands survive being pasted.
It runs against a pinned real-repository corpus, keeps targets separate from
the regression gate, and runs nightly. See
[benchmarks/dx_scoreboard/README.md](../benchmarks/dx_scoreboard/README.md)
for boards, instruments, and the ingest format, and
`metrics/dx-scoreboard/baseline.json` for the committed baseline.

Each nightly run also keeps one dated receipt and renders one trend page
(`cargo xtask dx-trend`, [#14795](https://github.com/EffortlessMetrics/ripr-swarm/issues/14795)).
The page ranks every measured metric by its distance from the target declared
in `scoreboards.toml`, farthest first, with the previous comparable night, the
value a week earlier and a sparkline over the last 14 nights. Wall time and
memory compare only with receipts from the same runner class, and a
per-repository metric compares only with nights that measured the same
repositories at the same pinned workloads. A scoreboard `below_target` verdict
stays off the bar even when the rounded value equals the target, and partially
measured passes are counted and marked. Failed,
incomplete and not-measured metrics are listed by board and never count as at
the bar; an unreadable old receipt is skipped with a warning. The
page is in the run's job summary and the `dx-trend` artifact; receipts
accumulate in the `dx-trend-receipts` artifact (newest 120 kept). It adds no
gate.

## Current Baseline

Release-ladder numbers live in [Position on 2026-11-04](#position-on-2026-11-04).
Other counts are generated, not copied here:

- Repository orientation inventory: `cargo xtask current-state` writes
  `target/ripr/reports/current-state.{json,md}`; `--json` also prints the JSON.
  Its coverage is checkout repository identity, workspace version/MSRV,
  declared development/release authorities, the command-catalog entry count,
  four retired goal-authority markers in the current roadmap section, registered
  artifact counts by kind/recorded status, and support-row counts by tier.
  The counts and sorted structural violations reuse `repo-contract-report`'s
  ledger-plus-fragments and support collectors. `cargo xtask current-state --check`
  rejects those existing violations as well as the retired markers and an empty
  catalog; missing/malformed required inputs produce named failure. JSON and
  readable Markdown state the remaining coverage limitations. These counts do
  not establish filesystem completeness, semantic implementation or earned
  support. The broader inventory and drift coverage remains open under [#2330](https://github.com/EffortlessMetrics/ripr-swarm/issues/2330).
- Registered artifact and support structure: `cargo xtask repo-contract-report`
  writes `target/ripr/reports/source-of-truth-graph.{json,md}` from the artifact
  ledger and its fragments, support rows, and existing structural diagnostics.
  Use `cargo xtask check-doc-artifacts` and `cargo xtask check-support-tiers`
  for their dedicated checks. These establish registered paths, relationships,
  recorded statuses, and supported proof references within their checked scope;
  they do not decide semantic implementation completeness, earned support
  tiers, live issue acceptance, or release authorization.
- Capability status: `cargo xtask metrics` and
  [Capability matrix](CAPABILITY_MATRIX.md).
- Fixture, golden and verdict-corpus results: `cargo xtask fixtures`,
  `cargo xtask goldens check`, `cargo xtask verdict-corpus check`.
- Speed, memory and first-run: `cargo xtask dx-scoreboard` and
  `metrics/dx-scoreboard/baseline.json`.
- Panic-family inventory: `cargo xtask check-no-panic-family`.

## Anti-Metrics

These are useful context but bad primary goals:

- number of warnings
- number of generated probes
- coverage percentage
- whole-workspace graph size
- number of lines of code

The product should optimize evidence quality, not raw output volume.

Line count is especially misleading for `ripr` PRs. A large evidence-heavy PR
can reduce risk when it supports one production behavior with fixtures, goldens,
specs, docs, and metrics. A small PR can increase risk when it changes multiple
contracts without a traceability chain.
