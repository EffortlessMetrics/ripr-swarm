# Exact workflow input retrieval

The release controller needs the independently prepared bindings, ship packet,
retained catalog and transaction request before it can perform live admission.
For a tag event, those files cannot be supplied as dispatch arguments or committed
into a candidate that already has its final identity.

`release-authority bootstrap-workflow` obtains those four data files from one
exact retained Actions artifact. A separate locator block sits outside the
canonical authorization block in the same owner comment. The event envelope
already binds the complete comment body by SHA-256, including that context.
The authorization packet and event-envelope schemas remain unchanged.

## Prepare the data artifact

The artifact contains exactly these regular files, at its root:

| Name | Consumer |
| --- | --- |
| `bindings.json` | Live record and workflow verification |
| `ship.json` | Authenticated publication-input owner |
| `catalog.json` | Complete retained-origin inventory |
| `request.json` | Selected transaction owner |

Each file is a nonempty UTF-8 JSON object of at most 1 MiB. Duplicate JSON fields,
an extra or missing member, and renamed/case-aliased members are refused. No
member is executed. The ZIP parser admits at most four members, 4 MiB of complete member
bytes and an 8 MiB archive. It reuses the retained-origin owner's complete ZIP
format checks without extracting archive paths. These are byte bounds, not a
measurement of total process memory or time.

Retain the exact repository ID/name, run ID/head commit, artifact ID and archive
SHA-256 from the actual artifact upload. An artifact display name, latest run or
current run attempt is not a substitute. Preparing or uploading this data
artifact is not a release action or a qualification receipt.

## Render the locator before posting the owner record

Create the closed locator JSON with these fields in the renderer's order:

```json
{"schema":"ripr.release.workflow_inputs.locator.v1","repository":"OWNER/REPOSITORY","repository_id":1,"run_id":2,"head_sha":"0000000000000000000000000000000000000000","artifact_id":3,"archive_sha256":"0000000000000000000000000000000000000000000000000000000000000000"}
```

The values above illustrate field shape only; use the observed artifact's actual
identities. Render the context without posting anything:

```bash
cargo xtask release-authority render-workflow-input-locator \
  --input workflow-input-locator.json --out target/release-input-context
```

Append the resulting `workflow-inputs-locator.md` to the rendered authorization
comment before its separately authorized posting. Its exact block is:

````markdown
<!-- ripr-workflow-inputs:v1 -->
```json
<single canonical locator line emitted by the renderer>
```
````

There must be exactly one input-locator marker and schema occurrence. Unknown or
duplicate fields, noncanonical locator bytes and unsupported versions refuse.
Then bind the complete posted comment's actual body digest in the existing tag
or continuation envelope. Do not edit a posted record to add or replace inputs.

## Read-only workflow invocation

```bash
cargo xtask release-authority bootstrap-workflow \
  --remote origin --out target/release-inputs
```

The command takes its event, repository, workflow, actor and run/attempt facts
from the runner and checks the actual in-progress Actions attempt. A continuation
uses the exact `release_authorization` string delivered in the event. A push uses
the observed annotated tag, requiring an unforced creation and equal local,
remote and event tag identities. No caller flag supplies an event or locator.

The command checks the exact comment location/body/edit state, captures the
specified artifact through the existing fixed-host GET owner, requires the
complete four-file inventory, and re-reads the record and runtime observations.
It writes the original data bytes and `workflow-inputs-receipt.json` only after
those checks. After successful argument parsing, a new invocation invalidates
its previous named receipt before observation. Parsing failures leave that
receipt untouched; it cannot stand in for a successful invocation.
Sibling reports are retained. The outputs belong under an ignored evidence
directory or outside tracked source, because live execution requires a clean
source checkout.

## Admission and execution remain separate

Bootstrap success reports `data_captured`. Its receipt explicitly leaves
authorization and qualification unevaluated, artifact creation-attempt origin
unestablished, and write authority, execution start, public mutation and
publication-credential requests false. The input locator has no operation,
environment, credential or channel permission field.

The workflow must next perform the actual live record/event and selected-input
verification from [RELEASE_AUTHORIZATION.md](RELEASE_AUTHORIZATION.md). The
execution command constructs fresh process-local authority and compares the
complete ship/catalog/request bytes; neither the bootstrap receipt nor an
eligibility job output is an execution permit. Environment routing, durable
execution, channel transports and real reserved-event qualification remain with
the [#1646 controller](https://github.com/EffortlessMetrics/ripr/issues/1646).

The existing complete artifact identity checks do not borrow the run's latest
attempt, status or conclusion as artifact creation-attempt or qualification
evidence. This input retrieval does not alter that boundary.
