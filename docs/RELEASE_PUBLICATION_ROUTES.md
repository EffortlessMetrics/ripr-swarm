# Publication route admission and execution start

`release-authority verify-publication-route` verifies the actual live workflow
event, authenticated ship inputs and complete captured origin bytes before
emitting a scheduling diagnostic. It shares the existing live admission and
retained-input owners; it does not parse a saved receipt into authority.

## Reviewed routes

The following names are source contracts for workflow wiring. This change does
not establish that the environments or secrets exist in GitHub and does not
create or alter them.

| Profile | Transaction | Publication channel | Environment | Credential identifier |
| --- | --- | --- | --- | --- |
| `public_rc` | `github` | `github_prerelease` | `github-prerelease-publish` | `RIPR_GITHUB_RELEASE_TOKEN` |
| `stable_core` | `github` | `github_release` | `github-release-publish` | `RIPR_GITHUB_RELEASE_TOKEN` |
| `stable_core` | `crates_io` | `crates_io` | `crates-io-publish` | `CARGO_REGISTRY_TOKEN` |

GitHub packets must authorize exactly the selected publication channel and
`git_tag`; crates packets must authorize exactly `crates_io`. Every route requires
durable consumption-record and named-environment permission, exactly one matching
environment and exactly one matching credential identifier. Arbitrary names,
another channel's credential, control-token identifiers, extra environments or
credentials, and unsupported profile/transaction pairs refuse. Superseding
packets remain held pending independently verified predecessor history.

The pure route value is metadata only. It cannot start execution, read a secret,
construct a publication lease or authorize a write. The live controller must
authenticate the packet and selected inputs again, use the same route validator,
and compare its observed `RIPR_RELEASE_ENVIRONMENT` before starting execution or
reading the publication credential.

## Command and receipt

After the [input bootstrap](RELEASE_WORKFLOW_INPUTS.md), supply the exact record
locator and four prepared documents to the live verifier:

```bash
cargo xtask release-authority verify-publication-route \
  --repository OWNER/REPOSITORY --issue ISSUE --comment COMMENT \
  --expected-body-sha256 COMPLETE_COMMENT_BODY_SHA256 \
  --bindings target/release-inputs/bindings.json --remote origin \
  --ship-packet target/release-inputs/ship.json \
  --retained-catalog target/release-inputs/catalog.json \
  --transaction-request target/release-inputs/request.json \
  --out target/release-route
```

The uppercase values above are placeholders for the actual event-bound locator;
the command independently re-fetches that record. There is no fixture, caller
event, channel or environment override. After successful argument parsing, each
invocation invalidates its own previous `publication-route-receipt.json` before
observation, preserving sibling evidence. Argument-parsing failures leave that
previous receipt untouched; it must never substitute for a successful invocation.

The successful receipt contains the complete retained-input diagnostic and the
fixed channel/environment/credential identifier. For GitHub routes it also
checks the [exact body and public-subject custody](reference/release-github-payload.md)
from the same captured bytes; retained controls cannot become uploads. Its
outcome is `eligible_for_environment`; its write authority, execution start, external
mutation and publication-credential requests remain false. It does not claim
artifact creation-attempt provenance, product qualification, installed secrets
or completed publication.

## Workflow and execution contract

The workflow may use this freshly generated diagnostic to schedule only the
corresponding statically named environment job. It must not evaluate an arbitrary
dispatch string or copied receipt as an environment selector. The selected job
must check out the same authorized source and reconstruct current live admission,
sealed inputs, captured bytes and durable start in the execution process. Job
outputs and cross-job artifacts carry data only.

The successful receipt also supplies a 64-character lowercase hexadecimal
`concurrency_key`. It hashes a domain-separated canonical JSON identity containing
the authenticated repository ID/name, version, exact event ref (null for a
continuation without a tag ref), candidate commit/tree, profile and transaction
kind. Run/attempt, authorization, record and request IDs are excluded: another
invocation or grant for the same release identity must not acquire another lock.
The three supported route identities remain distinct.

Selected writer jobs must validate that key and use the same
`release-publication-<concurrency_key>` job concurrency group with cancellation
disabled. Read-only eligibility can run concurrently. The key schedules exclusion;
it grants no authority and does not prove GitHub's native scheduling behavior.
The actual controller still repeats admission and checks durable start/currentness
after the job is released to run. Pending-run replacement and actual duplicate-writer
controls require native workflow evidence.

Build the executable before injecting a channel credential into its execution
step. The control credential used for durable GitHub records remains separate
from the publication credential; the live controller observes its actual user
or bot account rather than substituting the event actor or an App identifier.
This source change configures no credential values or account permissions.

Reserved-probe execution, marketplace/Open VSX continuation, actual workflow
wiring and native reserved-event proof remain with the
[#1646 controller](https://github.com/EffortlessMetrics/ripr/issues/1646).
The npm continuation is not an implemented v1 transaction. This command does not
silently promote those routes into the three supported publication cases.

## Execution start

Inside the admitted environment job, run `release-authority record-publication-start`
with the same arguments as
`verify-publication-route`. Set `RIPR_RELEASE_ENVIRONMENT` to the statically named
job environment. Supply the separate control token as `GH_TOKEN`. Its account
must be observable through GitHub's authenticated user endpoint and permitted
to record consumption on the authorization issue. The command captures the
retained inputs again, verifies the route, reads the actual control account and
rechecks the admitted event before a single comment POST.

The start records the run, authorization, event envelope, exact reserved tag
where applicable, and every selected channel in its initial state. After the
POST the command independently reads the complete comment index and rechecks
the event, run and selected inputs. Before sending, it exclusively creates a small
intent file in the runner's temp directory under the run ID and release identity.
A second invocation on that runner cannot resend an ambiguous first POST.
The durable source of truth is the authorized issue. A lost response can be reconciled only from
the exact canonical body and authenticated comment. A missing or contradictory
readback, multiple starts, an edited record or a start from another run stops
the operation. Inspect the journal after an uncertain outcome. A workflow rerun
can verify its existing start. Its whole comment must agree with the canonical
writer rendering, including on resume. On a runner retaining an earlier send
intent, the consumption ID and any acknowledged POST response must match the
visible record. On a fresh runner, this checkpoint identifies the currently
visible start only; it cannot establish previously observed or deleted comment
IDs. The command pins that first verified comment identity before reporting
success. Further invocations on that runner must agree. A rerun with no visible
start is refused. When
successful, `publication-start-receipt.json` identifies the durable comment.

The checkpoint has no publication credential or channel transport. GitHub
issue comments have no atomic create-if-absent operation. The workflow must
use the release-identity concurrency group above before running the command.
A subsequent channel writer must check that exclusion and obtain fresh
authority, current transaction state and channel-specific intent before it
writes. The start receipt alone cannot grant publication.

## GitHub publication

For a `github_prerelease` or `github_release` route, run
`release-authority publish-github` in the same environment job after
`record-publication-start`, with the same arguments. The job must:

- keep `RIPR_RELEASE_ENVIRONMENT` set to the route's environment;
- keep the control token as `GH_TOKEN`, for revalidating the admission;
- supply the publication credential as `RIPR_GITHUB_RELEASE_TOKEN`. That token
  needs write access to the repository's contents. The command passes it to
  `gh` only, as that child's `GH_TOKEN`, for every transaction read and
  write.

The command refuses unless this run's durable execution start is visible. It
re-reads the admission before every write. It never creates or moves a tag,
replaces an asset or retries a write. See
[the live transport](RELEASE_GITHUB_TRANSACTION.md#live-transport) for the
writes and the receipt. The crates.io leg is a separate command.
