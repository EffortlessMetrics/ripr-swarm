# Python Judged PR Panel Report (RIPR-SPEC-0092)

schema 0.1 — authority boundary: review_advisory_only

## As-of identity

- panel digest: `395d38f6376a7fe4c3bda9b70594699eb02658bf563fb38628a3b03ae268a3a7` (3 envelope file(s))
  - `fixtures/python-judged-pr-panel/manifest.json` sha256 `fbc08cd8b7f768170d55b4a9718a8d418650d4c666910b282491e48fabfebe2d`
  - `fixtures/python-judged-pr-panel/scaled-judged.json` sha256 `7cec3773713e475ea6a4be04aa01b4587587bf9ff07b4860bdcb6939453548ec`
  - `fixtures/python-judged-pr-panel/starter-judged.json` sha256 `0a94e05890b4c3a4549921490ce628e7d98424200433441e6603f961db1d84c8`
- replay records: `metrics/python-judged-pr-panel/replay` — binary `ripr 0.11.0 (9fab5c50dd8fa9a773f56d22dbf80444561a8f08)` sha256 `5dcb273fecdb0c77699986760877b23c300dbd4a05b8e6854991a7f8c49043ea` (record schema 0.1)
- adjudications: `metrics/python-judged-pr-panel/adjudications`

## Counts

- selected: 11
- replayed: 3
- not_run: 8
- adjudicated: 3
- pending_second_role: 0
- disputed: 0
- inconclusive: 0
- stale_row: 0
- stale: 0
- anchor_stale: 0
- mismatched: 0
- comparison_unavailable: 0
- unjudged: 8
- no_replay_record: 0

## Coverage

### By direction

| value | selected | replayed | adjudicated |
| --- | --- | --- | --- |
| should_gap | 3 | 1 | 1 |
| should_limit | 3 | 1 | 1 |
| should_stay_quiet | 5 | 1 | 1 |

### By repository

| value | selected | replayed | adjudicated |
| --- | --- | --- | --- |
| anyio | 1 | 0 | 0 |
| click | 1 | 0 | 0 |
| flask | 1 | 0 | 0 |
| jinja | 1 | 0 | 0 |
| six | 1 | 0 | 0 |
| sqlalchemy | 1 | 0 | 0 |
| structlog | 1 | 0 | 0 |
| synthetic-pricing | 2 | 2 | 2 |
| synthetic-routes | 1 | 1 | 1 |
| tenacity | 1 | 0 | 0 |

### By behavior family (a row counts under each of its shapes)

| value | selected | replayed | adjudicated |
| --- | --- | --- | --- |
| api_json | 1 | 1 | 1 |
| click_typer | 1 | 0 | 0 |
| pytest_library | 8 | 2 | 2 |
| unittest_library | 1 | 0 | 0 |

### By oracle alignment (`unrecorded` for rows without an observed alignment)

| value | selected | replayed | adjudicated |
| --- | --- | --- | --- |
| changed_sink_token | 1 | 0 | 0 |
| orthogonal | 2 | 0 | 0 |
| unknown | 4 | 0 | 0 |
| unrecorded | 4 | 3 | 3 |

### By limitation kind (`none` for rows that name no static limit)

| value | selected | replayed | adjudicated |
| --- | --- | --- | --- |
| decorator_indirection | 1 | 1 | 1 |
| none | 9 | 2 | 2 |
| timeout | 1 | 0 | 0 |
- relation basis: unavailable — the retained panel schema carries no typed relation-basis field; coverage by relation basis is disclosed unavailable rather than invented

## Separate error rates (two-error lattice; no combined score)

- false_actionable: numerator 0 / denominator 2 — rate 0.000 (undecided 0)
  - coverage boundary: adjudicated rows whose expected_direction admits false_actionable (should_stay_quiet, should_limit) with a decided label
  - denominator cases: synthetic-decorator-indirection-should-limit, synthetic-direct-boundary-assertion-should-stay-quiet
  - as-of: binary `ripr 0.11.0 (9fab5c50dd8fa9a773f56d22dbf80444561a8f08)` sha256 `5dcb273fecdb0c77699986760877b23c300dbd4a05b8e6854991a7f8c49043ea` (bound by the denominator cases' own replay records)
- false_exposed: numerator 0 / denominator 2 — rate 0.000 (undecided 0)
  - coverage boundary: adjudicated rows whose expected_direction admits false_exposed (should_gap, should_limit) with a decided label
  - denominator cases: synthetic-boundary-flip-weak-oracle-should-gap, synthetic-decorator-indirection-should-limit
  - as-of: binary `ripr 0.11.0 (9fab5c50dd8fa9a773f56d22dbf80444561a8f08)` sha256 `5dcb273fecdb0c77699986760877b23c300dbd4a05b8e6854991a7f8c49043ea` (bound by the denominator cases' own replay records)
- wrong_target: flagged 0 of assessed 0 (unassessed 3, disputed_axis 0)
- invalid_command: flagged 0 of assessed 0 (unassessed 3, disputed_axis 0)
- limitation_correctness (adjudicated `should_limit` rows): precise 0, imprecise 0, wrong_kind 0, over_limited 0, undecided 0, disputed_axis 1, not_adjudicated 2

## Cases

| case | direction | row kind | replay outcome | candidate | mismatches | adjudication | roles |
| --- | --- | --- | --- | --- | --- | --- | --- |
| anyio-repeat-times-boundary | should_stay_quiet | judged | not_run | n/a | n/a | unjudged | n/a |
| click-compat-stream-attr-predicate | should_gap | judged | not_run | n/a | n/a | unjudged | n/a |
| flask-config-from-envvar-empty-string-boundary | should_gap | judged | not_run | n/a | n/a | unjudged | n/a |
| jinja-do-round-method-validation-predicate | should_stay_quiet | judged | not_run | n/a | n/a | unjudged | n/a |
| six-moveditems-version-conditional | should_limit | judged | not_run | n/a | n/a | unjudged | n/a |
| sqlalchemy-getitem-negative-index-boundary | should_limit | carryover | not_run | n/a | n/a | unjudged | n/a |
| structlog-logfmt-invalid-key-boundary | should_stay_quiet | judged | not_run | n/a | n/a | unjudged | n/a |
| synthetic-boundary-flip-weak-oracle-should-gap | should_gap | seed | complete | weakly_exposed | none | adjudicated | independent_adjudicator, python_domain_adjudicator |
| synthetic-decorator-indirection-should-limit | should_limit | seed | complete | static_unknown | none | adjudicated | independent_adjudicator, python_domain_adjudicator |
| synthetic-direct-boundary-assertion-should-stay-quiet | should_stay_quiet | seed | complete | exposed | none | adjudicated | independent_adjudicator, python_domain_adjudicator |
| tenacity-stop-after-attempt-boundary | should_stay_quiet | judged | not_run | n/a | n/a | unjudged | n/a |

## Notes

- Replay comparisons are advisory divergence data (RIPR-SPEC-0092 PR B); mismatch and comparison-unavailable counts are disclosed for context and never enter a rate, a denominator, or a threshold evaluation.
- The historical combined denominator n=7 is not inherited; every rate here states its actual achieved denominator.
- No single quality score is computed: false_actionable and false_exposed keep separate numerators, denominators, and rates.
- Coverage by relation basis is disclosed unavailable: the retained panel schema carries no typed relation-basis field, and none is invented here.
- `stale` counts replay records whose evidence identity no longer binds the current inputs: a prior-actual stale note, a diff digest that no longer matches the retained fixture, a row kind that changed since the record was written, or an anchor that moved (or a record written before the anchor echo existed) — the `anchor_stale` count and each case's `anchor_stale_reason` name that last kind. `not_run` includes selected rows that have no replay record in the read directory.
