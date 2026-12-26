# GitHub release transaction

Owner: [ripr#1644](https://github.com/EffortlessMetrics/ripr/issues/1644).
Status: decision core, read-only observer, driver, offline rehearsal and the live
transport behind `release-authority publish-github`. No real release has been
published with it.

The transaction publishes one release and one exact set of assets for one
release candidate. The exact annotated tag must already be reserved by
[ripr#1652](https://github.com/EffortlessMetrics/ripr/issues/1652), under the
[single-tag-owner amendment](https://github.com/EffortlessMetrics/ripr/issues/1644#issuecomment-5467559960).
This transaction never creates, replaces, moves or deletes a tag. It never
replaces or deletes another public object, and it resumes only when everything
already present is exact.

## What exists

`xtask/src/release_github_transaction/` holds these parts:

| Part | Role |
| --- | --- |
| `model.rs` | The typed request and the reasons it can be refused |
| `inventory.rs` | Classification of observed tag, release, asset and provenance state |
| `plan.rs` | `decide`: the single next step, completion, or a terminal stop |
| `observe.rs` | The read-only GitHub observer that produces an inventory |
| `driver.rs` | The loop that drives steps through a transport to a receipt |
| `simulate.rs` | An in-memory remote for rehearsal |
| `origin.rs` | Actual retained origins and complete member-byte custody, requiring sealed ship inputs |
| `origin_archive.rs` | Closed bounded ZIP capture without filesystem extraction |
| `origin_http.rs` | Fixed-host, bounded GET adapter through the existing process owner |
| `http.rs` | Bounded `gh api` exchanges: fixed-host GETs and the three release writes |
| `live.rs` | The live transport: revalidate, read, write one step with custody bytes |

`cargo xtask release-github-transaction-observe --request <request.json>`
reads GitHub and prints the inventory. `cargo xtask
release-github-transaction-plan --request <request.json> --authorization
<authorization.json> --inventory <inventory.json>` evaluates supplied files
and prints the decision as JSON with
`schema: ripr.release.github_transaction.decision.v1`. It exits nonzero for a
stop.

`cargo xtask release-github-transaction-rehearse --request <request.json>
--authorization <authorization.json> [--fault <fault> | --resume-after
<uploads>]` drives the whole transaction against an in-memory remote and
prints the receipt. It touches nothing outside the process.

`cargo xtask release-authority verify-retained-inputs` is the reachable
read-only custody entry. It observes the actual workflow, constructs the
single authenticated ship/catalog projection and captures every exact Git or
Actions-artifact member, including non-uploadable controls. See
[captured retained inputs](RELEASE_AUTHORIZATION.md#captured-retained-inputs)
for flags, bounds and the diagnostic receipt. The capture requires the sealed
input value; a supplied transaction authorization file cannot invoke it as
live authority. Captured bytes do not establish artifact creation-attempt
origin, qualification or signed provenance. A later writer must consume this
custody together with actual execution admission and fresh revalidation.

The legacy `release-upload-assets` command has been retired. Its version
argument and the contents of a local `dist/` directory could previously
trigger release creation and replacement of existing assets. The public
`release-server-binaries.yml` must switch its upload job to the live
transport below in the same public cutover that retires its legacy caller.
The source workflow cutover is owned by
[ripr#1646](https://github.com/EffortlessMetrics/ripr/issues/1646).

## Live transport

`cargo xtask release-authority publish-github` is the only way to write. It
takes the same arguments as `record-publication-start` and runs in the same
admitted environment job, after that command has recorded this run's
execution start. See
[GitHub publication](RELEASE_PUBLICATION_ROUTES.md#github-publication) for the
job contract. The command:

1. Observes the admitted workflow event, the sealed ship inputs and the
   captured retained bytes exactly as the start checkpoint does.
2. Requires a GitHub route, `RIPR_RELEASE_ENVIRONMENT` equal to the route's
   environment, and this run's own durable execution start.
3. Projects the authenticated packet onto the transaction's authorization:
   profile, request ID, source commit, tag ref, the reserved tag object
   derived by ripr#1652, allowed operations and the exact subject set. A
   packet with a crate subject or no tag event is refused.
4. Selects the GitHub body and public subjects from the captured bytes. No
   path, directory, glob or rebuild is read.
5. Drives the transaction. Before every write it re-reads the whole admission
   (event, start, record validity and selected inputs); a change refuses that
   write with `refused_before_write`.

Writes use the route's publication credential (`RIPR_GITHUB_RELEASE_TOKEN`)
as `GH_TOKEN` for the `gh` child only, for the transaction's reads as well,
so draft visibility is that token's. The control token in the job's own
`GH_TOKEN` revalidates admission and is never used to publish.

| Step | Request | Accepted answer |
| --- | --- | --- |
| Create the draft | `POST /repos/<repo>/releases` with tag, title, captured body, `draft: true`, the prerelease flag, `make_latest: "false"` and no target | `201`, a draft on the request's tag |
| Upload a subject | `POST uploads.github.com/repos/<repo>/releases/<draft id>/assets?name=<name>`, the captured bytes on standard input | `201`, same name and size |
| Finalize | `PATCH /repos/<repo>/releases/<id>` with `draft: false`, the prerelease flag and `make_latest` (`"true"` only for stable) | `200`, not a draft, same id |

The draft ID for an upload comes only from the read that decided the upload.
Any other answer, or no complete answer, ends the run
`write_outcome_unknown`; nothing is retried. A rerun resumes from a fresh read.
The receipt `<out>/github-publication-receipt.json`
(`ripr.release.github_publication.receipt.v1`) carries the authorization,
request, run, execution-start comment, channel, provenance policy and the
transaction receipt. The command exits zero only when a fresh read shows the
release complete and that result is recorded on the authorization issue. See the
[completion record](RELEASE_PUBLICATION_ROUTES.md#completion-record).

Finalization requires a verified provenance attestation on every subject,
unless the verified ship policy records the explicit
`no_signed_source_provenance_attestation` nonclaim. That nonclaim reaches the
decision core only through the sealed ship inputs; no request, authorization
file or flag can select it.

Not established: a live write against GitHub. The write shapes follow GitHub's
REST documentation and are checked against a stateful in-process GitHub, not
the service.

## Observation

The observer runs `gh api --hostname github.com --method GET` and, for
provenance, `gh attestation verify`. Neither writes to GitHub. It refuses a request with violations before any read.

Repository and asset GETs use the existing owned binary-process capture with a
120-second deadline, 16 MiB JSON or 512 MiB asset output bound, and 64 KiB stderr
bound. Native process failure cannot promote a valid 2xx HTTP prefix into a
completed response. A normal `gh` exit 1 with an observed HTTP error status
retains that status for the existing visibility/404 classification; timeout,
missing process status, malformed HTTP and other process failures are unavailable.
Diagnostics omit raw stderr and credential values. This adapter exposes GET only.


| Read | Reported as |
| --- | --- |
| `repos/<repo>` does not answer this repository with `permissions.push = true` | tag and releases `unavailable`; nothing else is read |
| Tag ref answers 404 | `absent` |
| Tag ref points at a tag object whose target is a commit | `present`, annotated, with that tag object's id and that commit |
| Tag ref points straight at a commit, or at a tag of a tag | `present`, not annotated |

The plan compares the reported tag object id with the authorization's
`expected_tag_object`, so another annotated tag at the candidate is a conflict.
| Every release whose tag name matches ignoring case, drafts included | listed, with every asset from the paged asset endpoint |
| An expected asset, fully uploaded, downloaded with the listed length | SHA-256 of the downloaded bytes |
| An expected asset that is still uploading, fails to download, or downloads with another length | bytes `unavailable` |
| An asset the request does not expect | listed by name, not downloaded |
| Any other status, no answer, unparseable JSON, a missing field, or a listing that does not end within 50 pages | `unavailable` |

The write-permission check exists because GitHub answers 404 for a repository
a token cannot read and omits draft releases for a token that cannot write.
Without it a weak token would read an existing draft as absent.

Provenance is checked with `gh attestation verify` over the downloaded bytes
of a subject, and only when exactly one asset of that exact name downloaded
with the subject's SHA-256. The command binds the repository, the exact
certificate identity `https://github.com/<signer_workflow>@<source_ref>`
(`--cert-identity`; `--signer-workflow` would match a regular-expression
prefix), the source ref, the candidate commit as source digest, and refuses
self-hosted runners. The bytes are written to a temporary directory readable
only by the current user, since a draft's assets are not public yet. Its JSON output must also
name the subject with its digest. Anything else, including a subject that is
not uploaded yet, is `unavailable`: `gh` does not separate "no attestation"
from "could not check", so the observer never reports `missing`.

## Request

The request names the repository, mode (`public_rc` or `stable`), product
version, candidate commit and tree, the exact tag, title, body digest,
prerelease flag, ship-packet digest, stable-decision digest (stable only) and
the ordered expected subjects with size and SHA-256.

- The tag is an explicit field. It is checked against the mode and version but
  never derived from them: `public_rc` requires `v<version>-rc.<ordinal>` with
  `prerelease=true` and no stable decision; `stable` requires `v<version>` with
  `prerelease=false` and a stable decision.
- Subjects are plain file names in strict name order, unique ignoring case,
  and their canonical list must hash to `subject_inventory_sha256`. Each
  subject's `kind` is one of the GitHub asset classes a GitHub authorization
  packet may carry: `server_archive`, `server_manifest`, `checksums`, `vsix`,
  `attestation_bundle`.
- `provenance.signer_workflow` is `<repository>/.github/workflows/<file>.yml`
  and `provenance.source_ref` is `refs/heads/<name>` or `refs/tags/<name>`.
  The signing run's commit must be the candidate.
- `candidate_tree` is format-checked and bound into the request ID. No
  observation is compared with it: the tag names the commit, and the commit
  names its tree.
- The four other channels (crates.io, npm, VS Marketplace, Open VSX) are
  fields that must be `false`.
- Unknown and missing JSON fields are refused.

`request_id` is the SHA-256 of the request's canonical JSON, as bare lowercase
hex. The release authorization packet
([ripr#1651](https://github.com/EffortlessMetrics/ripr/issues/1651)) names that
value as its `transaction_request_id`. The request does not name the
authorization back, because each digest would then depend on the other.

## Authorization

`decide` takes an already-verified authorization: fields copied from the
verified packet, each compared with the request. Any difference stops with
`authorization_mismatch`.

| Field | Packet source | Must equal |
| --- | --- | --- |
| `profile` | `profile` | `public_rc` for `public_rc`, `stable_core` for `stable` |
| `transaction_kind` | `transaction.kind` | `github` |
| `transaction_request_id` | `transaction.request_id` | the request ID |
| `source_commit` | `source.commit` | `candidate_sha` |
| `event_ref` | `event.ref` | `refs/tags/<tag>` |
| `expected_tag_object` | the annotated tag object the authorization event pushes ([ripr#1652](https://github.com/EffortlessMetrics/ripr/issues/1652)) | 40 lowercase hex; see below |
| `subjects` | `subjects[]` as `{name, class, digest}` | the request subjects as `{name, kind, "sha256:" + sha256}`, as a whole set |
| `allowed_operations` | the allowed operation names | checked per step, below |

Digests stay in the packet's `sha256:<64 hex>` form; the request holds bare
hex and the comparison adds the prefix. A GitHub packet's subject catalog is
limited to the five GitHub asset classes, so no class is filtered out: a
packet subject the request does not list is a mismatch.

The tag object is the authorization event, and its bytes derive from the
packet, so its ID is known before the push. An annotated tag at the candidate
with any other object ID (another tagger, date or message) is a conflict, not
the authorized tag. The expected ID lives on the authorization rather than the
request because the packet names the request ID; the reverse would be a
digest cycle.

Verifying a packet is the verifier's job and is not done here. The
`--authorization` file is accepted as given for offline planning only. When the
transport lands, the authorization must be built from a live verifier record
(not a fixture replay), and a file path stays test-only.

| Step | Operation required |
| --- | --- |
| Create the draft release, and finalize it | `github_prerelease_create` (`public_rc`) or `github_release_create` (`stable`) |
| Upload a subject | `github_asset_upload` |
| Verify an already-complete public release | none |

`create_annotated_tag` is not an operation this transaction performs. An absent
reservation refuses even when an offline authorization file lists that name;
the transaction does not infer permission to create a replacement event.

## Decision

Each call reads one fresh inventory and returns at most one step. The
inventory records the repository and tag name it observed, even when nothing
was found, and the signer workflow and source ref its provenance was verified
against. An inventory for any other target or provenance policy stops with
`inventory_mismatch` before classification, so an empty snapshot of another
tag cannot read as "absent" for this one, and a verdict under one signer
cannot finalize a release that requires another.

| Exact observed state | Next step |
| --- | --- |
| Tag absent | Refuse: the reservation owner must supply the exact tag |
| Tag exact, no release | Create the draft release |
| Tag and draft exact, a subject absent | Upload the first absent subject |
| Tag, draft and all subjects exact, every provenance verified | Finalize |
| Tag, public release and all subjects exact, every provenance verified | Complete; nothing written |

Everything else stops:

| Observation | Stop |
| --- | --- |
| The inventory observed another repository, tag or provenance policy than the request names | `inventory_mismatch` |
| Tag, releases or an asset's bytes could not be read | `remote_unavailable` |
| Tag is absent, lightweight, at another commit, or another tag object than the authorized one | `remote_conflict` |
| Authorization profile, kind, request, commit, ref, tag object or subject set differs | `authorization_mismatch` |
| Release on another tag, or title, body or prerelease flag differs | `remote_conflict` |
| Two releases for the tag, or a release whose tag is absent | `remote_conflict` |
| An expected asset with other bytes, another size, a case-variant name, or attached twice | `remote_conflict` |
| An asset the request does not expect | `remote_conflict` |
| Provenance for any subject missing, unreadable, or observed more than once | `attestation_not_verified` |
| Public release missing an expected subject | `partial_public` |
| The step's operation is not allowed | `not_authorized` |

An asset is exact only when its downloaded bytes hash to the expected SHA-256.
Name, size and API metadata are not enough. `partial_public` is an incident:
nothing is uploaded to a finalized release.

## Driving and the receipt

`driver.rs` runs the loop: read, decide, prepare, perform one step, read again.

- Every step is decided from a fresh read made after the previous write.
- A transport's pre-dispatch check can refuse with `refused_before_write`.
  That step is not submitted or counted in `performed`; a failure after
  submission remains `write_outcome_unknown`. The default preparation is a
  no-op for the offline simulator. It is not a live execution permit.
- A step is performed at most once per run. If a fresh read still proposes a
  step that was already performed, the write was not observed and the run
  ends `step_not_observed`. It is not written again.
- A write that reports failure ends the run `write_outcome_unknown`. The
  receipt's last decision comes from a read made after the failure, so it
  shows what the write left behind. Nothing is retried.
- `complete` is only ever the decision on a read made after the last write.

A later run resumes from whatever the remote then shows, under the same rules.

The receipt (`ripr.release.github_transaction.receipt.v1`) carries the
outcome, the detail, every step the run attempted in order, and the last
decision with its classification, request ID and authorization ID.

## Rehearsal

The in-memory remote in `simulate.rs` starts with the exact reserved tag,
then holds one release and its assets. It refuses any write that would replace
or duplicate an object. The fixture reservation is an explicit starting premise,
not a simulated tag-creation step.

| `--fault` | What misbehaves | Expected outcome |
| --- | --- | --- |
| `none` (default) | Nothing | `complete`, four writes for two subjects |
| `upload_corrupts` | An upload stores other bytes | `stopped`, `remote_conflict` |
| `write_error_after_apply` | The draft is created but the write reports failure | `write_outcome_unknown` |
| `write_lost` | The draft write reports success and writes nothing | `step_not_observed` |
| `no_provenance` | No subject has provenance | `stopped`, `attestation_not_verified` |
| `reads_fail_after_write` | Every read after the first write fails | `stopped`, `remote_unavailable` |

`--resume-after <uploads>` starts with the reserved tag and a transaction
interrupted after the draft and that many uploads; a count above the number of
subjects is refused. The command exits zero only for
`complete` with the simulated release public. No fault ends with a public
release.

A rehearsal shows the loop and the decision core agree with each other. It
does not show that GitHub behaves like the simulated remote.

## Proof

`cargo test -p xtask release_github_transaction` selects the decision, observer
and driver controls. One sweeps all
1,000 combinations of tag, release, asset and provenance state the model can
observe and checks, against the classification alone, that a mutation is
proposed only when the object it writes is absent and everything present is
exact. Because the sweep trusts the classification, classification errors are
caught by the named conflict cases instead: removing the tag-object comparison
fails the "foreign annotated tag object at the candidate" case.
The absent-tag control supplies tag-creation authority and still requires a
refusal, while the same request with the exact reservation can create a draft.
The preparation-refusal control checks both the receipt and the actual write
hook: neither can count or attempt a write after that refusal.

The live transport tests in `live_tests.rs` run the real observer, decision
core, driver and custody against a stateful in-process GitHub: a fresh
publication writes exactly the custody bytes in four writes and then only
reads; a lost answer at each of the four writes is never retried and a rerun
completes without a duplicate; a revalidation refusal stops before the write
it guards; an answer for another release is an unknown outcome; an
unreserved tag or a foreign asset is never written over; and required
provenance keeps an unattested release a draft. Removing the revalidation
call, or making the nonclaim require attestations, makes these controls go
red. `github_publish_tests.rs` checks that the packet projection names its
own request in the real decision core and no other.

The decision tests use stand-in inventories. The observer tests use scripted
HTTP answers and check each row of the observation table, including that a
failed or partial read is never reported as absent or as a shorter list, and
that bytes other than the subject's are never offered for verification.

Observed against GitHub on 2026-11-22 with gh 2.89.0, read-only: the
`--include` output shape the parser expects, a 404 for a missing tag ref, and
an asset download whose SHA-256 matched the digest GitHub lists for it. The
command was also run end to end against an existing draft release with no
tag: it reported the tag absent, listed the one draft with its 13 assets, and
downloaded and hashed only the two the request expected. Not observed: an
annotated tag, since the repository read had none; whether GitHub returns a
release body byte-for-byte as submitted, which `body_sha256` depends on; and a
successful provenance verification. From the machine these checks ran on
`gh attestation verify` could not initialize a Sigstore verifier, so only its
refusal path ran, and the JSON shape `names_subject` reads is taken from gh's
documentation rather than a real verification.
