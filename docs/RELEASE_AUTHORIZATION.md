# Release authorization packets

An owner ruling written as issue prose and a tag-push event are different
objects. A workflow receives a ref, an actor and an event payload; it does not
receive permission because someone earlier wrote a sentence on GitHub. This
page describes the machine object that carries one owner decision
([ripr#1650](https://github.com/EffortlessMetrics/ripr/issues/1650),
[ripr#1651](https://github.com/EffortlessMetrics/ripr/issues/1651)): the
packet, the comment record that holds it, the authorizer policy, and the
read-only verifier.

Consumption records, the event envelope, the annotated tag and the pre-event
control (`prepare-tag`) belong to
[ripr#1652](https://github.com/EffortlessMetrics/ripr/issues/1652) and are
described from [Consumption records](#consumption-records) on, followed by
the verdict the triggered workflow computes for its own event (`verify-event`).
The read-only `verify-workflow` adapter binds that decision to the actual
runner and an independently read Actions attempt as the first source slice of
[ripr#1646](https://github.com/EffortlessMetrics/ripr/issues/1646).

## Commands

```bash
cargo xtask release-authority render-packet --input <packet-draft.json> [--out <dir>]
cargo xtask release-authority render-revocation --input <revocation-draft.json> [--out <dir>]
cargo xtask release-authority render-consumption --input <consumption-draft.json> [--out <dir>]
cargo xtask release-authority verify-record --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> [--fixture <dir>] [--out <dir>]
cargo xtask release-authority prepare-tag --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --executor-id <id> [--push exact-tag] [--fixture <dir>] [--out <dir>]
cargo xtask release-authority verify-event --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --event-name <name> --event-payload <event.json> --actor-id <id> --workflow-sha <sha> [--request <request.json>] [--pre-event-receipt <receipt.json>] [--fixture <dir>] [--out <dir>]
cargo xtask release-authority verify-workflow --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]
cargo xtask release-authority verify-probe --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]
cargo xtask release-authority render-probe-consumed --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> [--out <dir>]
cargo xtask release-authority verify-ship-inputs --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]
cargo xtask release-authority verify-retained-inputs --repository <owner/name> --issue <number> --comment <id> --expected-body-sha256 <hex> --bindings <bindings.json> --remote <remote> --ship-packet <ship.json> --retained-catalog <catalog.json> --transaction-request <request.json> [--out <dir>]
```

`render-packet` reads a draft, which is a packet without `authorization_id`,
checks it against the profile matrix, computes the identity and writes
`authorization-packet.json` and `authorization-comment.md`. `render-revocation`
does the same for a revocation. Neither posts anything. Posting the comment is
a separate action of the authorized maintainer account.

`verify-record` re-reads one exact comment and writes
`authorization-receipt.json` and `authorization-receipt.md`. It exits zero only
for an `authorized` record read live from GitHub. Its GitHub access is three
`GET` endpoints through `gh api -X GET`: the repository, one issue comment and
the comment listing of one issue. It creates no ref, comment or release and
requests no environment or credential.

`--fixture <dir>` replays saved API responses (`repository.json`,
`comment-<id>.json`, `issue-<number>-comments.json`) through the same verifier.
A replay can show any disposition, but its receipt carries
`"live_authority": false` and the command exits nonzero. A replay is never
authority.

A release candidate's cited ruling is a second comment, so its replay needs
that comment's own `comment-<ruling-id>.json` as well. `live_authority` is
true only when the record comment itself was read live: a run that reached the
repository but not the comment is `unavailable` and not live.

## The packet

A packet is one canonical JSON object with schema
`ripr-release-authorization-packet/v1`. Canonical means keys in byte order, no
insignificant whitespace, standard string escapes, printable ASCII text and
plain unsigned integers. Bytes that are not already in that form are refused,
which also refuses duplicate keys.

`authorization_id` is `sha256:` over the canonical packet with the
`authorization_id` field removed. Every field is always present. A field that a
profile does not use is an explicit `null`, an empty array or `not_authorized`.

| Field | Content |
| --- | --- |
| `schema`, `tool` | Packet schema and renderer version |
| `repository`, `programme_issue`, `record` | Repository id and name, the release programme issue, the issue that holds the record |
| `profile` | `reserved_probe`, `public_rc`, `stable_core` or `stable_channel_continuation` |
| `issuer` | Expected GitHub user id and login |
| `sequence`, `nonce`, `validity`, `supersedes` | Ordering, uniqueness, the validity window, and the one prior authorization this packet replaces |
| `version`, `source` | Exact version and source commit and tree |
| `evidence` | Digests of the ship packet, readiness, qualification, public-RC verification, cohort, stable decision and predecessor receipt, and the cited policy ruling |
| `workflow` | Workflow path, blob, commit, plan schema and plan digest |
| `transaction` | Kind (`github`, `crates_io`, `vs_marketplace`, `open_vsx`, `npm`, `probe`), schema, tool and request id |
| `event` | `annotated_tag_push` with the exact ref, or `exact_channel_continuation` |
| `allowed_operations`, `denied_operations` | Together they name every operation in the closed set |
| `channels` | `authorized` or `not_authorized` for each of the seven channels |
| `subjects` | Class, name and SHA-256 of each package or asset |
| `environments` | Per channel: environment name and credential names. Never a value |
| `executors` | GitHub user or app ids allowed to execute |
| `consumption`, `invalidation`, `stop_conditions`, `non_claims` | One-use policy and the fixed v1 statement lists |

### Profiles

Each (profile, transaction kind) pair is a closed boundary. A packet may use
less than its boundary; anything outside it is refused.

| Profile | Transaction | Channels | Event | Evidence required |
| --- | --- | --- | --- | --- |
| `reserved_probe` | `probe` | none | tag `v0.0.0-ripr-trigger-probe.<nonce>` | none; window at most 24 hours |
| `public_rc` | `github` | `git_tag`, `github_prerelease` | tag `v<X.Y.Z-rc.N>` | ship packet, readiness, qualification, cited policy ruling |
| `stable_core` | `github` | `git_tag`, `github_release` | tag `v<X.Y.Z>` | ship packet, readiness, qualification, public-RC verification, stable decision |
| `stable_core` | `crates_io` | `crates_io` | continuation | same as stable GitHub |
| `stable_channel_continuation` | `vs_marketplace` or `open_vsx` | that one channel | continuation | stable evidence plus predecessor receipt |

For both stable profiles, the repair cohort is optional under
[ripr#1637](https://github.com/EffortlessMetrics/ripr/issues/1637).
Keep `evidence.cohort` explicitly `null` when no study is supplied. When a study
is supplied, its digest is part of the authorization identity and must match
the verifier's exact input bindings; the stable decision dispositions any
material findings. Absence, fewer than five attempts, or zero improvements
does not require a placeholder digest. Probe and RC profiles still forbid
cohort evidence, and all other required evidence remains required.

Consequences of the matrix:

- A probe cannot name a public channel, a subject, an environment or a
  credential.
- A release candidate cannot carry a `.crate`, crates.io, a stable release, a
  marketplace or npm.
- Crates.io authority and tag or GitHub authority are separate packets. Neither
  implies the other.
- A continuation carries one channel, one environment and one VSIX. An npm
  continuation is refused in v1 because no npm transaction is ruled and
  implemented.
- A channel and the operation that mutates it are authorized together or not
  at all. An environment is bound to one authorized channel, and neither an
  environment name nor a credential name is shared.
- `branch_or_existing_ref_update` and `signing_key_operation` are in the
  operation set so that every packet denies them explicitly. No profile allows
  them.

## The record

The durable record is one GitHub issue comment:

````text
<!-- ripr-release-authorization:v1 -->
```json
{canonical packet on one line}
```

Context for people. Never parsed.
````

The body must hold exactly one marker of this family, immediately followed by
a `json` fence with a single line, and must name the packet schema once.
Prose, an unmarked block, two blocks or a marker of another version is not a
packet. A body containing a credential-shaped value is refused and the value
is not echoed in the receipt.

## Authorizer policy

[`policy/release-authorizers.toml`](../policy/release-authorizers.toml) lists
who may issue a packet for the public source repository. The numeric GitHub
user id is the identity. The login is checked for currentness: an id whose
login no longer matches the policy is refused until the policy is reviewed. A
display name, email, author association, repository membership or comment
location is never read. A packet cannot add its issuer or widen a profile
list. Verification after the policy's `review_after` date is refused.

## Verification

Given a repository, issue number, comment id and expected body SHA-256, the
verifier evaluates these checks in order and stops at the first that does not
pass:

1. `locator`, `repository_identity`: the observed repository id and name equal
   the locator and the policy.
2. `record_location`, `record_body_digest`, `record_unedited`: the exact
   comment, on the exact issue, with the expected bytes, never edited.
3. `secret_scan`, `packet_block`, `packet_canonical_bytes`,
   `packet_fields_and_profile`, `authorization_id`: one marked canonical packet
   that satisfies its profile and hashes to its own id.
4. `record_agreement`, `issuer_identity`, `authorizer_policy`: the packet names
   the place it was found, the comment author is the packet issuer, and that
   user id is a current policy authorizer for the profile.
5. `bindings`: every identity in the packet equals the value in the supplied
   bindings file. The packet does not vouch for its own candidate, evidence,
   workflow, transaction or subjects.
6. `policy_ruling`: for `public_rc`, the cited ruling comment is re-read as
   exact bytes written by a policy authorizer. Its prose is not parsed.
7. `validity_window`, `supersession`: the clock, read again after the last
   GitHub read, is inside the window and before the policy's review deadline,
   and no authorized later record supersedes or revokes the packet. A record
   that expires while GitHub is being read is `expired`, not `authorized`.

The bindings file is a JSON object with `profile`, `version`, `source_commit`,
`source_tree`, `workflow_path`, `workflow_blob`, `workflow_commit`,
`plan_schema`, `plan_digest`, `transaction_kind`, `transaction_schema`,
`transaction_tool`, `transaction_request_id`, `event_ref`, `evidence`,
`policy_ruling` and `subjects`. `policy_ruling` is the ruling comment the
caller expects the packet to cite (`issue`, `comment_id`, `body_sha256`), or
`null` for a profile that cites none.

### Dispositions

| Disposition | Meaning |
| --- | --- |
| `authorized` | Every check passed |
| `denied` | Issuer, policy or cited ruling refused, or the packet is not yet valid |
| `expired` | The validity window has elapsed |
| `superseded`, `revoked` | An authorized later record names this packet |
| `mismatched` | The record or a bound identity is not the expected one, or the comment was edited |
| `malformed` | No single canonical packet that satisfies its profile |
| `unavailable` | An observation could not be completed |

An HTTP 403, 404, 429 or 5xx, a TLS or transport failure, a timeout, a response
that does not parse, a comment without a complete author observation, an
issue with more than 1,000 comments and a comment listing that changes while
it is being read are all `unavailable`. The live listing is read twice and
accepted only when both passes are identical, because a comment created or
deleted between page requests can hide a record from a single pass. A 404 is
not treated as proof of deletion.

### Supersession and revocation

Only canonical records change a packet's standing. A later packet supersedes
an earlier one when it names that `authorization_id` in `supersedes`, has a
higher `sequence`, stays within the same repository, programme, record issue,
profile and transaction kind, and is itself an unedited record, free of
credential-shaped text, posted by the issuer it names, who is a policy
authorizer. A revocation is a record with marker
`<!-- ripr-release-authorization-revocation:v1 -->` and schema
`ripr-release-authorization-revocation/v1`.

A superseding packet retires the earlier one when it is posted, not when its
own validity window opens. Until that window opens neither packet is
authorized: the issuer who posted a replacement has withdrawn the original.

A comment that says "cancelled", an issue closure, a label, a reaction or an
edit revokes nothing. A later record that names the packet but is malformed,
edited, unauthorized or outside the boundary is listed in the receipt under
`ignored_candidates` and changes nothing. Revocation after an immutable public
mutation stops unused operations; it does not undo the completed object.

## Receipt

The receipt (`ripr-release-authorization-receipt/v1`) holds the locator, the
repository, comment, issuer and policy observations, the packet's profile,
identities, operation and channel matrices, subjects, environment and
credential names, executors, the supersession observations, every check with
its state, the disposition and reasons. `external_mutation_attempts` and
`credential_requests` are always `false`.

`live_authority` is `true` only when the record was read from GitHub in this
run. A replay, or a run that stopped before any read, carries `false`.

`receipt_id` is the SHA-256 of the canonical receipt without
`evaluated_at_unix`. It does not depend on the working directory, on when the
lookup ran or on the order in which GitHub enumerates comments.
The comment id, body digest and issuer id are evidence and are part of it.

## Claim boundary

An `authorized` receipt establishes that one exact, unedited record by a
policy authorizer was read from GitHub and matches the supplied inputs. It
does not bind that record to an event, reserve or consume it, create a tag,
request a credential or publish anything. It is static evidence about a
record and makes no claim about runtime or mutation-test outcomes.

The schemas of the transactions a packet names (GitHub, crates.io,
marketplaces) and of the release plan are owned by their own issues. This
verifier treats their schema names, request ids and digests as exact opaque
identities and compares them with the supplied bindings.

## Consumption records

A packet is one-use. Its reservation and consumption state (ripr#1652) is
derived from two durable sources and nothing else: the packet's exact remote
tag, for tag-backed packets, and canonical consumption records posted on the
packet's record issue.

`render-consumption` canonicalizes a draft (the record without
`consumption_id`), checks it, and writes `consumption-comment.md`. It posts
nothing and reads no remote state. A draft that contains a credential-shaped
value is refused and the value is not printed.

### The record

A consumption record is an issue comment that holds the marker
`<!-- ripr-release-authorization-consumption:v1 -->` alone on a line, followed
by one `json` fence with one line of canonical JSON, schema
`ripr-release-authorization-consumption/v1`. The field set is closed; a missing
or unknown field is refused. Flags are JSON booleans, not strings.

| Field | Content |
| --- | --- |
| `schema` | `ripr-release-authorization-consumption/v1` |
| `consumption_id` | `sha256:` of the canonical record without this field |
| `repository` | `id` and `name`, equal to the packet's |
| `record` | `issue`, equal to the packet's record issue, and `purpose` `release_authorization_consumption` |
| `issuer` | `user_id` and `login` of the account that posts the record |
| `authorization_id` | The packet this record is about |
| `event_envelope_id` | `sha256:` identity of the event the execution was bound to; opaque here |
| `tag_object` | The annotated tag object id for a tag-backed packet, `null` for a continuation |
| `run_id` | The workflow run, a positive integer; opaque here |
| `state` | One of the recordable states below |
| `channels` | One `{channel, result}` entry for each channel the packet authorizes and no other, ascending by channel; `result` is `completed_exact`, `failed_terminal` or `not_started` |
| `aggregate` | `pending`, `completed_exact` or `failed_terminal` |
| `credentials` | Booleans `requested` and `used`; `used` requires `requested` |
| `publication_performed` | Boolean; `true` also when a write by an earlier attempt of the run cannot be ruled out |
| `probe_tag_deleted` | Boolean for a `reserved_probe` packet, `null` for every other profile |
| `created_at` | `YYYY-MM-DDTHH:MM:SSZ`, not earlier than the packet's `created_at` |

Rules that tie the fields together:

- `aggregate` is `pending` exactly when `state` is `execution_started`.
- When the packet authorizes at least one channel, `aggregate` is
  `completed_exact` exactly when every channel result is `completed_exact`.
  A probe authorizes no channel and states its result directly.
- `completed_exact` needs a completed aggregate and `failed_terminal` a failed
  one.
- A probe record reports no publication and no credential request or use, and
  its state is `consumed` exactly when `probe_tag_deleted` is `true`.
- For every other profile `cleanup_pending` cannot be recorded and `consumed`
  needs a completed aggregate.

### Who may write one

A record counts only when all of these hold. Otherwise it changes nothing and
is listed under `ignored_records` with the reason.

- The comment is on the packet's record issue and has not been edited.
- The comment body holds no credential-shaped text. The value is never copied
  into the reason.
- The comment author's numeric id and login both equal the record's `issuer`.
- The author is in the authorizer policy with that login, or is one of the
  packet's `user` executors. An `app` executor entry does not match a comment
  author.
- The record names the packet's repository and record issue and satisfies the
  rules above for the packet's profile and channels.

A record that parses and names a different `authorization_id` belongs to
another packet and is neither counted nor listed. A comment that carries the
marker but does not parse is listed only when its body mentions this packet's
`authorization_id`. Prose, labels, reactions and issue closure are not read.

### States

`execution_started`, `completed_exact`, `failed_terminal`, `cleanup_pending`
and `consumed` can be recorded. `unused`, `reserved_tag_exact`, `conflict` and
`unavailable` are derived only and are refused in a record.

"Furthest" below is the latest of the counted records' states in the order
`execution_started`, `completed_exact`, `failed_terminal`, `cleanup_pending`,
`consumed`. The first matching row decides.

| Observation | State |
| --- | --- |
| The comment index or the remote tag could not be read | `unavailable` |
| A tag observation is supplied for a continuation, or none for a tag-backed packet | `unavailable` |
| A counted record names a tag object other than the expected one | `conflict` |
| Counted records carry both a completed and a failed aggregate | `conflict` |
| The remote tag exists with an object other than the expected one | `conflict` |
| No counted record, the exact tag exists | `reserved_tag_exact` |
| No counted record, the tag is absent or the packet is a continuation | `unused` |
| Probe: furthest is `consumed` and the tag still exists | `conflict` |
| Probe: furthest is `consumed` and the tag is absent | `consumed` |
| Probe: furthest is `cleanup_pending` and the tag is absent | `cleanup_pending` |
| Tag-backed: a record is counted and the tag is absent | `conflict` |
| Otherwise | The furthest recorded state |

Two sources that disagree are a conflict; neither is preferred. The order in
which GitHub enumerates comments does not change the state, the record list or
the ignored list.

### What each source contributes

- The remote tag shows that a tag-backed packet is reserved, and with which
  object. It cannot show that a packet was executed, and an absent tag cannot
  tell a deleted tag from one that was never created.
- Consumption records show execution, its result and, for a probe, that the
  tag deletion was recorded. A deleted probe tag with a counted `consumed`
  record is `consumed`, not `unused`. This is why the record is posted before
  the probe tag is deleted.
- Neither source is inferred from the other. An observation that could not be
  made is `unavailable` and is never read as absence.

### Claim boundary

This module derives one state from the comments and the tag observation it is
given. It posts nothing, creates and deletes no ref, and does not observe the
remote itself. The caller supplies the tag observation and the expected tag
object. A candidate job never receives issue-write permission; a consumption
record is posted by the separately authorized closeout.

A deleted probe tag for which no record was ever posted is indistinguishable
from an unused packet in these two sources, and is reported as `unused`. An
ignored record that names the packet is listed and does not move the state, so
a caller that must not reuse a packet treats a nonempty `ignored_records` as a
reason to stop and inspect. The derived state is static evidence about records
and one tag observation. It makes no claim about what a run did.

## Event envelope

The envelope (`ripr-release-event/v1`) is what a tag annotation or a
continuation request carries. It is derived, never authored: a pure function
of one verified packet and the locator of its record (repository, issue,
comment id, body SHA-256). It restates the event kind and ref, the target
commit and tree, the profile, the authorization id, sequence and nonce, the
workflow path, blob, commit and plan digest, the transaction request id, the
ship-packet digest, a digest of the subject list, the allowed executors, and
for a continuation its one channel, environment and predecessor receipt.

`event_envelope_id` is the SHA-256 of the canonical envelope without that
field. Because nothing in the envelope is chosen by whoever pushes or
dispatches, an observed annotation is never parsed for authority. It is
compared, byte for byte, with the envelope derived again from the re-fetched
record.

A continuation packet has an envelope only when it names exactly one channel
and one environment of that channel.

## The annotated tag

For a tag-backed packet the tag object is also derived:

```text
object <packet source commit>
type commit
tag <name from the packet's event ref>
tagger ripr-release-authority <release-authority@ripr.invalid> <packet not_before> +0000

<canonical envelope>
```

The tagger is a fixed label, not an identity claim, and the timestamp comes
from the packet. Two controllers therefore build the identical object, and
its id (`git hash-object -t tag`) is known before anything is pushed. Who may
push is the packet's executor list.

## Pre-event control

`prepare-tag` gathers observations and decides one of `ready`, `verify_only`,
`rejected` or `unavailable`. It always writes `pre-event-receipt.json`
(`ripr-release-pre-event-receipt/v1`) and exits zero only for `ready` or
`verify_only` on a record read live from GitHub.

Checks run in this order, and the first failure stops. A check that was not
reached is reported as `not_evaluated`.

| Check | Passes when |
| --- | --- |
| `record_authorized` | `verify-record`'s verdict on the re-fetched record is `authorized` |
| `tag_backed_packet` | the packet's event is an annotated tag push |
| `remote_identity` | every fetch and push URL of `--remote`, after `insteadOf` and `pushInsteadOf` rewriting, is the packet's repository on GitHub |
| `control_checkout` | the checkout has no uncommitted or untracked change and is at the packet's workflow commit |
| `candidate_tree` | the packet's source commit is present and has the packet's tree |
| `executor` | the declared `--executor-id` is in the packet's executor list |
| `consumption_state` | the packet is `unused`, or already reserved, started, completed or consumed for an RC or stable packet (verify only) |
| `remote_ref` | the tag ref is absent, or already holds the exact derived object |
| `push` | only with `--push exact-tag`: the one push created the tag |

Outcomes:

- The tag is absent and the packet unused: `ready`. Without `--push` nothing
  is pushed and the receipt names the one proposed refspec.
- The remote already holds the exact object: `verify_only`. Nothing is pushed.
  A second controller that loses the race lands here.
- The ref holds any other object: `rejected`. It is never replaced.
- Any other consumption state: `rejected`. That covers a probe packet that
  was already reserved, started or consumed, and any packet whose records
  show a terminal failure, a pending cleanup or a conflict. A new attempt
  needs a new packet, nonce and tag.
- The record, the comment listing, the checkout or the remote could not be
  read: `unavailable`. An unreadable remote is never read as an absent tag.

### The push

`--push exact-tag` is the only mutation in this module. The tag object is
written to the local object store, its id is compared with the planned id,
and one `git push` runs with exactly one `<object id>:<refs/tags/name>`
refspec. There is no force marker, glob, deletion, mirror or follow-tags, and
hooks are disabled for the push (`core.hooksPath=/dev/null`). A rejected push leaves the remote unchanged
and is not a reservation.

`--remote` must be a configured remote name. The tag read and the push go
nowhere but the packet's repository: a remote with any other fetch or push
URL is refused before either happens.

`--push` is refused with `--fixture`, since a replay is never authority, and
inside a CI or workflow run, since the release workflow must not create the
tag whose push triggers it. That guard reads `CI` and `GITHUB_ACTIONS` and
only prevents an accident; it is not a control against a workflow that unsets
them. `--executor-id` is a declaration by the caller, recorded as
`declared_executor_id`; the actor who actually pushed is observed and checked
by event verification. The authorizer policy is read from the control
checkout at the packet's workflow commit; this command does not compare it
with the default branch. The command uses the operator's own Git transport.
It reads no token, requests no environment, and creates no release, comment or
other ref.

### Claim boundary

A `ready` receipt says that these observations, at the time they were read,
permit this one tag. It is not the event verdict: the triggered workflow
re-fetches the record and re-derives the envelope and tag object itself with
`verify-event`. The tests run against local bare repositories and a stand-in
for each observation; no network remote was pushed to.

## Event verification

`verify-event` runs inside the workflow the event triggered. It trusts neither
the event nor the pre-event control. It re-reads the record, derives the
envelope and tag object again, and compares them with what the run observed:
the event name and payload, the tag object read from the repository, the
actor, the workflow file and authorizer policy in the workflow commit, and the
consumption state. It writes `event-receipt.json`
(`ripr-release-event-receipt/v1`) and exits zero only for `admitted` on a
record read live from GitHub. `verify_only` exits nonzero: the receipt records
the completed state, and a step that gates on this command's status does not
proceed. A workflow that wants a verification-only path reads `outcome` from
the receipt.

The workflow file and the authorizer policy are read from Git commit objects,
not from the directory the command runs in. The workflow blob is the one at
the packet's workflow path in the tree of the `--workflow-sha` commit. The
policy this run verified the record against must be byte for byte the policy
in the tree of the packet's workflow commit. A commit that is not in the local
object store reads as an absent file and is rejected.

The event sender is a GitHub account id. An App's id and its bot account's id
are different numbers, so an `app` executor entry never matches a sender, the
same as for a consumption comment's author. An App's event is authorized by
listing its bot account id as a `user` executor.

The packet, not the event, says which event may carry it. A tag-backed packet
is admitted only by a `push` event; a continuation packet only by
`workflow_dispatch` or `repository_dispatch`.

| Check | Passes when |
| --- | --- |
| `event_payload` | the event payload was read and is an object |
| `record_authorized` | the re-fetched record is `authorized` and an envelope derives from it; an authorized packet with no envelope is a written rejection that states why |
| `event_kind` | the event name is one the packet's event kind allows |
| `repository` | payload repository id and full name equal the packet's |
| `event_ref` | tag: the payload is an unforced creation of exactly the packet's tag ref |
| `tag_object` | tag: the ref holds an annotated tag whose id, and the payload's `after`, equal the derived id |
| `annotation` | tag: the tag message is byte for byte the derived envelope |
| `tagger` | tag: the tag name and tagger line are the derived ones |
| `target` | tag: the tag names the packet's commit, which has the packet's tree |
| `continuation_request` | continuation: the request bytes equal the derived envelope and its newline |
| `actor` | the supplied actor id is the payload sender and one of the packet's `user` executors |
| `workflow` | `--workflow-sha` equals the packet's workflow commit, the workflow file's blob id in that commit equals the packet's, and the policy read equals the policy in that commit |
| `consumption_state` | see below |
| `pre_event_agreement` | when a pre-event receipt is supplied, its authorization id, envelope id, tag object and record disposition equal this run's |

Consumption decides between a first run, a resume and a replay:

| State | Tag-backed RC or stable | Probe | Continuation |
| --- | --- | --- | --- |
| `unused` | rejected (the tag is the reservation) | rejected | admitted |
| `reserved_tag_exact` | admitted | admitted | rejected |
| `execution_started` | admitted (resume) | rejected | admitted (resume) |
| `completed_exact`, `consumed` | `verify_only` | rejected | `verify_only` |
| `failed_terminal`, `cleanup_pending`, `conflict` | rejected | rejected | rejected |
| `unavailable` | unavailable | unavailable | unavailable |

The record receipt id is not part of the pre-event agreement. It covers the
number of comments on the record issue, so an unrelated comment between the
two readings would otherwise refuse a valid event.

### What the receipt grants

`channel_authority` holds one boolean per channel and
`credential_request_eligible` one more. They are `true` only for an `admitted`
event and only for what the packet authorizes; a `verify_only`, `rejected` or
`unavailable` receipt carries `false` throughout. No packet string is emitted
for a workflow expression to interpret. A Rust consumer asks
`EventReceipt::authorizes(channel)`, which is the answer the booleans are
rendered from.

### One use

An admitted tag event stays admitted on a rerun until an `execution_started`
consumption record exists, and `verify-event` posts nothing. The release
workflow must post `execution_started` (rendered by `render-consumption`)
after an admitted receipt and before its first credentialed step. From then on
a rerun is a resume for a tag-backed RC or stable packet and a rejection for a
probe. Until that workflow exists, one use per authorization is not
established by this command alone.

### Claim boundary

`verify-event` decides from the observations it is given. `--actor-id`,
`--workflow-sha`, `--event-name` and `--event-payload` are observations only
when the calling workflow fills them from the runner's own context and not
from an input. This command cannot prove that it did; that wiring is part of
the release workflow
([ripr#1646](https://github.com/EffortlessMetrics/ripr/issues/1646)) and is
not established by that command alone. Its tests use synthetic event
payloads, not a real GitHub delivery.

## Live workflow observations

`verify-workflow` supplies the existing verifier with observations from a
github.com Actions runner. It reads `GITHUB_EVENT_PATH` and the runner's
repository, run, attempt, actor and workflow identities, then reads that exact
run attempt independently through the bounded GitHub reader. The API must
agree on repository and head repository, event, original actor, run ID,
attempt, head commit and workflow path, with the run still in progress and
its conclusion explicitly null. The actual triggering account of this
attempt must also be an authorized user executor. An App ID cannot stand in
for its bot account ID.

This adapter belongs to the top-level source workflow: its workflow commit
and run head must agree. The clean local checkout must be the packet's
workflow commit; the separately named product source commit must resolve to
the packet's source tree. The existing event verifier still checks the
workflow blob, pinned authorizer policy, delivered sender and repository,
exact annotated tag or continuation envelope, and durable authorization
validity. For a continuation, the exact string bytes come from
`inputs.release_authorization` on `workflow_dispatch` or
`client_payload.release_authorization` on `repository_dispatch`. There is no
fixture mode or command-line override for these runtime observations.

The complete stable comment index is checked for the execution start using
the consumption parser and author rules already used by the event owner.
One valid non-probe `execution_started` record may resume only for the same
event envelope, exact tag object (or no tag for a continuation), and run ID.
Another run's start, duplicate starts, or an invalid owned start refuse.
Malformed claims by unrelated commenters remain ignored. A rerun without a
retained start refuses. The adapter reads the live authority again and
requires the runtime, packet, event and full start-comment observation to be
unchanged before it writes its diagnostic `workflow-event-receipt.json`.
Revocation, expiry, a changed attempt, edited start or deletion of a known
start therefore cannot reuse the in-process result. Existing completed
states remain verification-only under the event owner, and a probe cannot
resume after its start.

The internal verified value has no JSON deserializer or caller-supplied
constructor. The rendered receipt remains evidence, not a serialized
execution capability. Before observation, the command invalidates only the
prior `workflow-event-receipt.json` in its output directory. A refused or
unavailable observation therefore leaves no earlier admitted result at that
name; if invalidation fails, observation does not begin. Sibling reports and
directories remain intact. This command posts no start or terminal record,
requests no channel credential and publishes nothing. The environment job's
[execution-start command](RELEASE_PUBLICATION_ROUTES.md#execution-start)
records and reads back a canonical start, and each channel writer
[records its completed result](RELEASE_PUBLICATION_ROUTES.md#completion-record).
A reserved probe is verified by its
[own commands](RELEASE_PUBLICATION_ROUTES.md#reserved-probe). Marketplace
continuations remain a later #1646 slice. GitHub comments are mutable and deletable, and comment
POST is not a mutex; read-only admission does not establish exactly-once
publication. The public workflow integration and real reserved probe are
also still required.

## Authenticated publication inputs

`verify-ship-inputs` extends the same live, read-only observation path with a
bounded [ripr#1469](https://github.com/EffortlessMetrics/ripr/issues/1469)
publication-input reader. It takes the exact retained ship packet, retained
catalog and current transaction request as data. Each input is a regular file
of at most 1 MiB, captured once; oversized, empty or unreadable input refuses.
There is no fixture mode or caller override for the actual event, actor or
workflow. The source checkout must remain clean, so retained inputs and
outputs belong outside tracked source or under an ignored evidence path.

The identity dependency is one-way:

1. The live authorization's `evidence.ship_packet` is
   `sha256:<64 lowercase hex>` over the exact ship bytes.
2. Those ship bytes carry the catalog digest and explicit selected policy.
3. The existing transaction request carries the same ship digest as bare
   64 lowercase hex. Its own canonical `request_id()` must equal the live
   packet's request identity. The ship file never embeds that request ID.

Ship and catalog JSON use keys in byte order, standard JSON escaping and no
insignificant whitespace or trailing newline. The reader compares the exact
parser's serialization with the supplied bytes, so duplicate keys and
alternate spellings cannot silently normalize. Identity and size fields are
plain positive integers. The complete ship file is hash-bound; this reader
interprets only its closed `publication_inputs` object. Other outer fields
remain the full ship producer's responsibility and grant no operation here.

The outer schema is `ripr.release.ship_packet.v1`. Its required projection
schema is `ripr.release.publication_inputs.v1`, with these fields:

| Field | Required identity |
| --- | --- |
| `repository` | Exact live repository `id` and `name` |
| `source` | Exact live product source `commit` and `tree` |
| `product_version` | Core `MAJOR.MINOR.PATCH`; distinct from the public RC tag ordinal |
| `decision` | Exactly `ship`; absent, unknown or `do_not_ship` refuses |
| `retained_catalog_sha256` | Bare SHA-256 of the exact canonical catalog bytes |
| `github` | Explicit null, or `body_sha256`, `subject_inventory_sha256` and the existing ordered `ExpectedSubject` objects |
| `crates_io` | Explicit null, or `package_set_sha256` and the existing dependency-ordered `PackageNode` objects |
| `signed_provenance` | One of the two closed policy variants below |

The current channel's complete request is checked by its existing owner,
including schema, profile/mode, source, stable-decision digest, inventory,
names, versions and the exact request ID. GitHub `product_version` equals
the projection's core version, while the authorization version equals the
request tag without `v`; `0.11.0-rc.1` is not silently treated as stable.
Every crate keeps its own manifest-derived version. The package preparation
owner derives the complete workspace roster; this reader does not infer
first-party origin from normalized manifests or hardcode package names.
The complete request subjects must match the live packet's subjects exactly.
Metadata for another channel grants no channel authority and does not replace
that channel's full request validation when it is selected later.

### Retained catalog

`ripr.release.retained_catalog.v1` contains one ordered `members` array of
1 through 256 objects. Each has `name`, `role`, `channel`, positive `size`,
bare byte `sha256` and a closed `source`. Names and source paths are bounded
relative paths without empty, dot or parent components, backslashes or
control characters. Duplicate or case-aliased logical names and repeated
physical source/member identities refuse. One artifact ID cannot be rebound
to different run, head or archive facts.

| Role | Meaning |
| --- | --- |
| `release_body` | Exactly one GitHub release-text member, bound to `body_sha256` |
| `public_subject` | Exact named GitHub subject with the selected size and digest |
| `package_archive` | Exact `<name>-<version>.crate` member for the selected package node |
| `retained_control` | Qualification/build/control bytes included in complete artifact custody, never an upload subject |

Channels are `github` and `crates_io`. Missing subjects, extra public members,
relabelled public subjects, changed size/digest and ambiguous release bodies
refuse. Controls are explicit members, never silently filtered from an
artifact to make its inventory appear complete.

The two supported source variants are:

- `git_blob`: `repository`, `repository_id`, exact `commit`, relative `path`
  and exact `blob` ID.
- `github_actions_artifact`: `repository`, `repository_id`, exact positive
  `run_id` and `artifact_id`, exact `head_sha`, bare `artifact_sha256` and
  relative archive `member`.

The catalog authenticates these locators and byte identities. The transport
owner still has to independently observe the repository/run/artifact and
capture the complete exact bytes before an execution path can use them.
This command does not download artifacts or prove that they exist. GitHub's
artifact metadata does not establish its creation attempt; `run_attempt` is
not a supported source field. Reading a later run attempt cannot supply that
missing origin witness or transfer its qualification to an older artifact.
The separately verified current execution attempt remains an event fact.

### Selected provenance policy

`{"disposition":"required"}` retains real subject provenance verification
as an obligation of the later byte/transport join. This reader does not
claim any subject attestation was verified.

The other variant is `not_applicable_with_reason`, with a nonempty bounded
`reason`, the exact `nonclaim` string
`no_signed_source_provenance_attestation`, and `accepted_scope` containing
`kind: "git_blob"`, `repository`, exact `commit`, relative `path`, bare
content `sha256` and explanatory `section`. The reader checks that the named
Git object is a commit, reads the file bytes through the existing bounded
Git owner and compares the exact digest. Missing, changed, foreign or
unavailable scope evidence refuses. The section is context, not parsed
prose authority. The live authorization approves this explicit policy by
approving the exact ship digest. Denying `provenance_attest` alone never
constructs the nonclaim, and no `AttestationState::Verified` is invented.

The private `VerifiedShipInputs` value has no deserializer, clone or public
constructor. Only an actual verified workflow can construct it; the command
revalidates the live workflow and exact policy bytes before writing
`ship-inputs-receipt.json`. The receipt records the exact nonclaim/scope or
the remaining Required verification, and explicitly reports artifact custody,
creation-attempt provenance and full ship readiness as unestablished or not
evaluated. It grants no live write authority. Before any observation, only a
prior receipt with that exact name is invalidated; other evidence survives.

This is the reachable A2 reader after A1 event observation. A3 still has to
join durable execution start/readback and the real channel transport. Final
fan-in, legacy writer retirement and public workflow
integration remain later #1646 slices. The full #1469 ship-generation and
readiness outcome stays open, as do the accepted deferred attestation
programmes; this bounded input join does not restore them.

## Captured retained inputs

`verify-retained-inputs` uses the same live workflow and sealed ship-input
construction, then downloads the exact retained origins. It accepts the same
flags and has no fixture, actor, event or workflow override. The existing
metadata command remains available; it does not perform these downloads.

The capture owner consumes the actual private `VerifiedShipInputs` value.
It cannot be constructed from a saved receipt, a supplied catalog alone or a
bare provenance-policy view. The command revalidates the actual workflow and
selected policy bytes immediately before capture and again before emitting
its receipt. Captured bytes stay in memory for this invocation; a pathname
is never reopened to stand in for them.

| Origin | Actual observations required |
| --- | --- |
| Git blob | Exact repository ID/name, commit, complete nonrecursive tree path, ordinary file mode and blob ID, followed by raw blob bytes with the selected size and SHA-256 |
| Actions artifact | Exact repository ID/name, run ID/head, artifact ID and its run/repository/head binding, nonexpired metadata and archive digest, followed by the exact archive bytes and complete member inventory |

Git tree traversal is bounded to 32 path components. JSON responses use the
existing duplicate-key-refusing parser and are capped at 16 MiB. Each GET has
a 120-second process deadline, bounded output/drain and fixed GitHub API host;
the adapter exposes GET only. A non-successful process refuses even when its
captured HTTP/JSON prefix is valid. It uses existing operator read access
without requesting a channel publication credential. Missing, unreadable, changed or
ambiguous observations refuse; there is no artifact-name search, local-byte
fallback or substitution from another run.

The complete catalog has at most 256 members and 512 MiB of declared/captured
body bytes. Downloaded compressed artifacts also have a 512 MiB aggregate
bound. Each ZIP is checked without filesystem extraction: regular members,
portable relative names, complete central/local-header agreement and coverage,
supported compression, exact CRC/length and bounded decompression. Duplicate
or case-aliased names, file/directory collisions, links, hidden local entries,
prefix/trailing bytes and unsupported container shapes refuse. Signed 32-bit
streaming descriptors are supported; ZIP64 and multi-disk containers are not.
Raw local and central ZIP64 sentinels/extra tags refuse even with an ordinary
footer or normalized equal sizes. Every central member also names disk zero.
The declared central region contains exactly the declared entry count, with
no surplus headers or unlisted bytes.
These are byte-count bounds, not a claim about total process memory or speed.

One artifact is downloaded once. Its entire member set must equal the
authenticated catalog group, including every `retained_control`. Controls
are captured and reported, never filtered away or promoted to upload subjects.
Every actual member's size and digest must match; changing the archive digest
alone cannot bless changed or omitted member bytes. Logical names and
physical origin members remain distinct and cannot be aliased to another role.

The receipt is `retained-inputs-receipt.json`, schema
`ripr.release.retained_inputs.receipt.v1`. It retains the complete authenticated
input receipt, actual workflow-event receipt, separate executing run/attempt,
catalog digest and each actual captured member's size/digest. It reports
`captured_and_matched_in_this_invocation`, while artifact creation-attempt
origin remains `not_established` and qualification remains `not_evaluated`.
The run API's current attempt, status or conclusion cannot establish which
attempt created these artifact bytes or transfer its qualification to them.
The selected provenance nonclaim or remaining Required obligation stays in
the authenticated input receipt; byte capture does not verify an attestation.

Before observation, only a prior `retained-inputs-receipt.json` is invalidated.
A failed origin read or changed workflow admission therefore leaves no old
capture admission under that name; sibling workflow/ship receipts survive.
The output is diagnostic evidence, not a reloadable execution capability.
This command writes no execution start, control record, tag, release or asset.
The actual A3 execution/attempt owner, real channel transport, terminal
consumption and public workflow integration remain later #1644/#1646 work.
