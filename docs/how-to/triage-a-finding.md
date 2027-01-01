# Triage a Finding

Use this guide when a `ripr` finding looks surprising. The goal is to decide
whether the changed behavior needs a test, whether the analyzer needs a
follow-up, or whether the team has a bounded, documented exception to carry.

`ripr` reports static exposure evidence. A finding is not a runtime test result,
and a suppression is not a replacement for a missing discriminator.

## 1. Keep the finding identity

Run the check that produced the finding and save its exact finding id and
path. In `ripr check --json` the id is each finding's `id` field (for example
`probe:src_lib.rs:predicate:fd8dd9a2`); `finding_routes[]` and suppression
entries name the same value `finding_id`. Detailed reports keep suppressed
findings visible, so the identifier is also the durable reference for later
review.

```text
ripr check --root . --json
```

Once `.ripr/suppressions.toml` exists (step 4), add
`--suppression-policy .ripr/suppressions.toml` for suppression-aware findings
JSON; without that file the flag exits `2`.
Diff-scoped badge formats (`badge-*`) load the repository manifest and apply the
same `finding_id` or path-glob (optionally `static_class`-narrowed) matching as
`--suppression-policy`; prefer an exact finding id when the exception applies
to one finding.

## 2. Inspect the evidence

Use `explain` for the human-readable finding and `context` for the compact
related-test packet:

```text
ripr explain --root . <finding-id>
ripr context --root . --at <finding-id> --json
```

Check the changed sink, the related test or oracle evidence, and any stated
static limitation. If the finding describes behavior that should be covered,
add or repair the test. If the analyzer appears to align the wrong entities,
capture the exact finding id, source location, command, and current commit when
filing the analyzer follow-up.

### Read the examined tests

A finding lists the related tests ripr examined (up to a bounded number),
including ones whose assertions did not match. Each line gives the test file, line and name, then why that
test did not count as noticing the change being wrong, or what ripr could not confirm about it:

```text
related test tests/it.rs:3 discount_runs uses no oracle; misses: has no assertion
```

`ripr explain` prints the same list, counts those tests by verdict under "Why
this verdict", and names there any further tests ripr kept. In JSON the same
facts are `related_tests[].miss` (a controlled value) and `related_tests[].why`
(the sentence). Both are omitted when ripr recorded no reason, for example for
a test whose assertion catches an `exposed` change. A populated `observation_unconfirmed`
is an unknown, not an established miss. The reason does not change the
finding's class. Use it to choose a follow-up from the table below. Rust, Python
and TypeScript findings carry it (the preview adapters emit a subset of the
values), and Perl findings carry only `observation_unconfirmed`, on a narrow set
of weakly exposed rows. `no_call_path`,
`no_assertion`, `assertion_not_observing`, `assertion_inert`,
`assertion_admission_unproven` and the legacy `assertion_not_credited` can
appear under any class, because they describe a single test. The other values
are assigned for `weakly_exposed` and `reachable_unrevealed`, never appear on
`exposed`, and can remain on a finding later withheld as `static_unknown`. The
exception is `observation_unconfirmed`, which is also recorded for single rows,
from their own assertion or for a reach-only test, including on `exposed` and
`static_unknown` findings.
On an `exposed` finding the check already exists, so a row's miss is no reason
to add one; it describes that row's own assertions. A test whose check is a
panic guard or `#[should_panic]` can read `no_assertion` even when it is the
test that catches the change.

| `why` reads | `miss` value | What to do |
| --- | --- | --- |
| no established call path to the changed code | `no_call_path` | The test is linked by name or file location only. Check that it is the right test; if it is, call the owner from it. |
| has no assertion | `no_assertion` | Check that the test reaches the changed owner through its public path (a test linked only by name may not), then add an assertion on the changed value. If it does not reach the owner, fix the call or use the test that does. |
| asserts, but not on the changed value | `assertion_not_observing` | Check that the test reaches the changed owner through its public path (a test linked only by name may not), then move or add the assertion so it observes the changed value, error or field. If it does not reach the owner, fix the call or use the test that does. |
| assertion not credited: ripr could not establish that this assertion counts here | `assertion_not_credited` | An assertion exists, but ripr could not confirm it counts here: a same-named local macro or a feature cfg on the test, for example. Current Rust analysis reports this case as `assertion_inert` or `assertion_admission_unproven` instead, so this value now appears only in legacy artifacts. The finding's note names the cause; if it is a macro, read it. If it expands to a real check, file an analyzer follow-up; if not, replace it with the language's standard assertion. |
| assertion inert: this test's assertion has a shape that can keep it from running as a standard check here | `assertion_inert` | The assertion's shape (a shadowed or opaque macro, a conditional path) can keep it from running as a standard check. When every refused assertion in the test sits in the same construct, the row names it instead, for example "this test's assertion is inside a `for` loop, which may run zero times". This does not prove it never runs. Read the note's cause; if the assertion is meant to run, replace it with the language's standard assertion or move it out of the conditional path. |
| assertion admission unproven: ripr could not establish that this assertion counts here | `assertion_admission_unproven` | ripr could not confirm the assertion counts here, which is an analyzer limit rather than a defect in the test. If it expands to a real check, file an analyzer follow-up; otherwise use the language's standard assertion. |
| assertion too weak to tell the old behavior from the new | `weak_assertion` | Replace `is_ok`, `unwrap` or a broad comparison with the exact expected value. |
| ripr could not confirm that this assertion observes the changed behavior | `observation_unconfirmed` | This is an unknown, not a found miss: an assertion may already exist. To settle it, run that test, undo only this change and run it again: if only the second run fails its assertion, the test already covers the change; treat it as an analyzer gap and file a follow-up. |
| the preview adapter could not confirm that this assertion observes the changed behavior | `observation_unconfirmed` | The TypeScript and JavaScript form of the row above: the same unknown, not a found miss, with the reason named. Settle it the same way: run that test with and without this change. |
| no test input reaches `<boundary>` | `missing_input` | Add a case whose input is the boundary value named. |
| no input this test passes was seen reaching (or entering) `<value>`, or selecting arm `<value> =>` | `missing_input` | The TypeScript and JavaScript form of the row above, read from one test file's text. Check for an input ripr could not see, then add the case. |
| no assertion pins `<value>` | `missing_exact_assertion` | Assert the exact value named, such as the error variant or field. |

## 3. Choose fix, follow-up, or suppression

- **Fix the behavior gap** when the changed behavior lacks a meaningful test.
- **File an analyzer follow-up** when the evidence is misclassified or the
  static limitation needs product work. Keep the finding visible while that
  work is pending.
- **Suppress only an accepted exception** when the team has reviewed the gap,
  can name its owner and reason, and has a bounded review or expiry date.

Do not suppress a finding merely to improve a badge. Suppressed findings remain
in detailed reports. The badges, `repo-exposure-summary-json`, and `ripr check`
with `--suppression-policy` count them as suppressed rather than as gaps.

## 4. Add a durable suppression

The current contract is a hand-authored `.ripr/suppressions.toml` file. Start
from the [suppression example](../suppressions.example.toml), then copy only
the entries that apply into the repository's `.ripr/suppressions.toml`.

The file must start with `schema_version = 1`; keep that line when you copy
entries from the example.

Every entry needs:

- `kind = "exposure_gap"` with either an exact `finding_id` or a repository-
  relative `path` glob. A path glob may use `static_class` to narrow the
  matching exposure class, and policy health requires it for exposure-gap
  entries.
- `kind = "test_efficiency"` with `test`; `path` is optional but useful when
  test names repeat. `static_class` is not applicable to this kind because it
  has no exposure class.
- non-blank `owner` and `reason`.

Use `/` in repository-relative paths. Keep selectors narrow, add `expires`
and policy-health dates where appropriate, and avoid unknown fields: the
manifest parser rejects them. Preview-language entries also need
`language_status = "preview"` until the repository policy promotes that
language.

The path-glob example in the example file applies to both explicit
`--suppression-policy` findings runs and implicit `badge-*` suppression. For
those badge counts, a path-only entry may optionally use `static_class` to narrow the
matching exposure class. Exact `finding_id` entries remain supported and
continue to identify one finding precisely.

## 5. Check suppression health

Run the read-only policy report after editing the manifest:

```text
ripr policy suppression-health --root .
```

Review the generated files:

```text
target/ripr/reports/suppression-health.json
target/ripr/reports/suppression-health.md
```

The report highlights missing ownership or reasons, stale review windows,
overbroad scope, unknown selectors, missing policy metadata, and preview
language metadata gaps. It does not create, apply, delete, or gate
suppressions.

## 6. Re-run the normal check

Run the same check mode used by the workflow or local review. For a findings
format (such as the default, `--format json`, `github` or `sarif`), add
`--suppression-policy .ripr/suppressions.toml`; badge formats refuse the flag.
In the default output, confirm that the finding is still listed under
`Suppressed by policy` and has moved from the gap counts to the suppressed
count; in JSON it carries `suppressed: true`. In `badge-json`, which loads the
file itself, confirm `suppressed_exposure_gaps`. Do not expect the
`repo-badge-*` gap counts to change. Revisit the exception before its
`review_by` or `expires` date; an expired entry no longer applies and is reported as a
warning.

For the full schema and policy-health field definitions, see the
[configuration reference](../CONFIGURATION.md#riprsuppressionstoml). The
repository does not currently provide a `ripr suppress` convenience command;
that is separate follow-up work.
