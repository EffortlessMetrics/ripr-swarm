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

A reserved probe has no publication route and is verified by its
[own command](#reserved-probe). Marketplace/Open VSX continuation, actual
workflow wiring and native reserved-event proof remain with the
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

## Completion record

When a writer's last fresh read shows its whole transaction public and exact,
the same process records that result on the authorization issue. The control
token posts one `completed_exact` consumption record that names every
authorized channel, this run, its event envelope and its tag object. The writer
receipt is written first, so a failed recording never loses the publication
evidence.

- Only completion is recorded. A stopped, refused or uncertain publication
  leaves the state at `execution_started`, and a rerun of the same run may
  resume it. Closing such an authorization as `failed_terminal` ends every
  resume, so it stays an owner decision made with
  [`render-consumption`](RELEASE_AUTHORIZATION.md#consumption-records).
- The admission is read again before the POST. The POST is sent at most once
  per runner. The durable state is then read back and must be `completed_exact`,
  with this run's start unchanged and the exact record visible once.
- A recorded authorization is `verify_only`: no later run or rerun of it is
  admitted as a writer.
- `publication-completion-receipt.json` identifies the comment. The writer
  exits nonzero when the result cannot be confirmed, although the publication
  is complete. Read the issue first. If no completed record is there, rerun the
  failed job: the writer finds everything public, writes nothing and records
  the result. The packet must still be valid at that time. After it expires,
  the owner posts the record by hand.
- A rerun that wrote nothing still reports `publication_performed`, because an
  earlier attempt of the run may have written.

## Reserved probe

A [`reserved_probe` packet](RELEASE_AUTHORIZATION.md#profiles) lets the owner
push one disposable tag and see the real tag event reach the controller without
publishing ([#1501](https://github.com/EffortlessMetrics/ripr/issues/1501)). Two
read-only commands support it. Both take the arguments of `verify-workflow`.

`release-authority verify-probe` runs in the triggered workflow, after the input
bootstrap. It admits the live event exactly as a publication does, then requires
the route and GitHub writer owners to refuse the packet. It also requires that
no published GitHub Release uses the tag. It writes `probe-receipt.json`, with
those refusals, and `probe-cleanup-pending-comment.md`.

The closeout order is fixed, because a deleted tag with no record cannot be told
from one that never ran:

1. The owner copies the first record from the run and posts it on the
   authorization issue, keeping the receipt with the closeout evidence. The
   workflow's own token cannot post it: a record counts only from an authorizer
   or a named executor.
2. The owner deletes the exact probe tag.
3. `release-authority render-probe-consumed` reads that the tag is absent and
   that the first record is visible, then writes `probe-consumed-comment.md`.
   The owner posts it. Until then the authorization stays `cleanup_pending`.

Finish all three inside the packet's window, which is at most 24 hours. An
expired packet is no longer a live authorization, so the last command refuses
it. For a probe that failed, write the first record with
[`render-consumption`](RELEASE_AUTHORIZATION.md#consumption-records) and the
aggregate `failed_terminal`; the last record repeats that result.

The input bundle still needs its four files. The probe reads only
`bindings.json`; the other three may be `{"reserved_probe": true}` and are not
evaluated. The receipt lists that, and everything else it did not look at. It
does not show that the server, crate or VSIX builds, their attestations or the
marketplaces work, and it is never release authority. #1501 also asks for that
complete no-publish build graph.

## Publication workflow

[`release-publication.yml`](../.github/workflows/release-publication.yml) is the
source workflow that wires the commands above for
[#1646](https://github.com/EffortlessMetrics/ripr/issues/1646). It is started
only by a `workflow_dispatch` that carries the exact `release_authorization`
continuation string; the packet names this file as its workflow path and binds
its blob, so any edit to it needs a fresh authorization.

1. `eligibility` builds xtask, runs `bootstrap-workflow` and
   `verify-publication-route` with the read-only job token, refuses any
   environment outside the three reviewed routes and emits only the route's
   environment name and `concurrency_key`.
2. One writer job per reviewed route (`github-prerelease`, `github-release`,
   `crates-io`) runs only when that environment was selected. It holds the
   `release-publication-<concurrency_key>` group with cancellation disabled,
   builds the controller before any credential is present, repeats bootstrap
   and route verification in its own process and requires the same key and
   environment.
3. It then runs `record-publication-start` with the control token
   (`RIPR_RELEASE_CONTROL_TOKEN`, passed as `GH_TOKEN`), followed by its single
   channel writer: `release-authority publish-github` for the two GitHub routes
   (adding `RIPR_GITHUB_RELEASE_TOKEN`) or `release-authority publish-crates-io`
   (adding `CARGO_REGISTRY_TOKEN`). Each writer takes the same arguments as the
   start command. A writer exits 0 only on a complete publication whose
   [result is recorded](#completion-record); the GitHub writer's receipt is
   `<out>/github-publication-receipt.json`.

The workflow is a **no-publication canary**: the start and writer steps carry a
literal `if: false`. A literal condition is fixed when GitHub parses the file,
so no earlier step, environment file or job output can switch it. A canary run
repeats admission and stops without recording a start, reading a credential or
publishing. Removing the literals is a separate reviewed change. The route
module's workflow tests check this file against `for_packet` (environments,
credentials, job conditions, concurrency, step order and read-only token
permissions). They walk the whole document and refuse any reference to the
`secrets` context except a plain `${{ secrets.NAME }}` env value on a start or
writer step: the control token on both, and the route's own credential on the
writer only. Every other step must run unconditionally. Every start and writer
step is gated, or none is, and none may be ungated until both writer commands
exist in `release-authority`. The `secrets` match ignores case, as GitHub
context names do, and the file must be ASCII both as text and after YAML
parsing: GitHub's case folding goes beyond ASCII (`ſ`, U+017F, upper-cases to
`S`), and a double-quoted escape such as `"\u017Fecrets"` keeps the file ASCII
while the parsed value is not. The forbidden-text rules below also apply to
every parsed key and value, so an escape cannot spell them either. The file
may use no explicit YAML tag and no double-quoted scalar (read from parser
events), so a tag cannot turn a value into a number, boolean or null that the
walk skips, and no escape can make the parsed text differ from the raw text.
Every `secrets` in the raw file must also reach the parsed walk, so a comment
cannot hold one. The only actions allowed are the two SHA-pinned ones (checkout
and the Rust toolchain), and `continue-on-error`, `shell` and `defaults` are
refused at every level, so a failed admission stops the job and no wrapper sees
a later step's environment. The tests also refuse environment-file and
indirect-expansion writes, the legacy `release-upload-assets` uploader,
`gh release`, `cargo publish`, `--clobber` and a tag trigger.

Only the crates.io route can be reached from this file. Both GitHub routes are
tag-backed: their packets are admitted only on a `push` of the annotated tag,
and this workflow has no tag trigger, so a dispatch with a GitHub packet stops
in `eligibility`. The swarm copy is therefore a crates.io-only canary. The
public cutover adds the tag trigger, and the workflow tests then require each
reviewed route to have an event the live verifier admits.

This change configures no environment, secret or ruleset. Those settings,
GitHub's native concurrency behavior and a real reserved-event run remain
[#1501](https://github.com/EffortlessMetrics/ripr/issues/1501) evidence.

### Public cutover of the server-binary upload

Public ripr's `release-server-binaries.yml` still runs on `v*` tags and its
`upload` job calls `release-upload-assets` with `contents: write`. Swarm retires
that command, so the public promotion must remove the writer in the same
cutover:

- carry swarm's read-only `release-server-binaries.yml` rehearsal (no tag
  trigger, `contents: read`, no upload job) in place of the public file, so the
  tag event no longer starts an uploader;
- keep the public `attest` job's subjects available to the retained-origin
  catalog instead of an upload job: the GitHub writer publishes the exact
  captured bytes named by the authorization, never `dist/*`;
- carry `release-publication.yml` with the writer steps still gated off and a
  `push` trigger for the annotated release tags, so the GitHub routes become
  reachable, then switch the steps on in a separate reviewed change once the
  environments and secrets exist;
- carry `publish-extension.yml` and `release-vsix.yml` together, so the public
  extension workflow stops attaching its own VSIX and the release transaction
  uploads the one that `release-vsix.yml` retained;
- check that no public workflow names `release-upload-assets`,
  `gh release upload` or `--clobber` before the first real publication.

The public file must not keep the old upload job for even one tag event after
the command is gone: that event would fail midway rather than publish through
the verified transaction.
