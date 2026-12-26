# crates.io release transaction

Owner: [ripr#1649](https://github.com/EffortlessMetrics/ripr/issues/1649).
Status: retained-package preparation, decision core, read-only observer, driver,
offline rehearsal and the live transport. Only `release-authority
publish-crates-io`, inside an admitted and started workflow run, uploads.

crates.io publication is not atomic across packages, and a published version
can never be replaced. The transaction therefore uploads one package at a
time, in dependency order, only when the registry does not have it, and never
twice under one authorization.

## What exists

`xtask/src/release_crates_io_transaction/plan.rs` holds the typed request, the
classification of observed registry state and `decide`. `observe.rs` holds
the read-only registry observer.

`cargo xtask release-crates-io-transaction-prepare --source <root> --stage
<root> --packages <directory> --ship-packet <file> --stable-decision <file>`
derives the existing request from the complete publishable workspace roster
and the exact retained archives. It prints a preparation receipt to stdout;
it neither reads registry state nor grants execution authority.

`cargo xtask release-crates-io-transaction-observe --request <request.json>`
reads the registry and prints the inventory. `cargo xtask
release-crates-io-transaction-plan --request <request.json> --authorization
<authorization.json> --inventory <inventory.json>` evaluates supplied files
and prints the decision. It exits nonzero for a stop.

`cargo xtask release-crates-io-transaction-rehearse --request <request.json>
--authorization <authorization.json> [--fault <fault> | --resume-after
<published>]` drives the whole transaction against an in-memory registry and
prints the receipt. It touches nothing outside the process.

`cargo xtask release-authority publish-crates-io` is the live transport. See
[Live transport](#live-transport).

## Retained-package preparation

The package roster is owned by `publish_rehearsal::roster`, alongside the
existing package/rehearsal producer. It runs
[Cargo metadata](https://doc.rust-lang.org/cargo/commands/cargo-metadata.html) with
`--format-version=1 --no-deps --offline --locked`, so Cargo supplies workspace
membership, inherited fields and dependency origins. The command has no
package-selection option. Source and stage must be explicit Git workspace
roots at one exact commit and tree. Every member manifest, including a
`publish=false` member, and the root manifest must equal their committed
bytes in both inputs. Cargo's workspace root is independently canonicalized;
its path spelling does not substitute another filesystem root.

The projection includes every member that admits crates.io publication and
orders it after its first-party dependencies. A first-party edge must name
the exact workspace package and version, use an unconditional, non-optional
normal or development dependency, and retain its observed workspace origin.
Its observed path must equal that member's workspace directory and its source
must be null: a same-name Git or registry-only dependency is not evidence of
that local origin. Path dependencies outside the complete workspace,
unsupported registry sets, cycles, optional/conditional/build first-party
edges and ambiguous names refuse preparation. This bounded graph is sufficient
for the selected support-package/facade route; future graph shapes need an
explicit owner change. Normalized `.crate` manifests do not decide first-party
origin.

The retained directory must contain exactly one `<name>-<version>.crate`
file for each publishable member. Missing, extra, non-regular and symlink
entries refuse. Each file is read once into bounded memory. Those captured
compressed bytes drive the request size/digest, the closed archive inventory
and the eventual upload payload; the preparation never silently repacks or
reopens a pathname to assemble the payload.

The closed reader admits one gzip stream and one complete tar archive with
regular files under the exact package root. It rejects concatenated streams,
hidden content after the tar trailer, duplicate or unsafe paths, file/parent
collisions, links, extended PAX members and unsupported permissions. The
archive's original manifest must equal the roster's committed manifest, its
Cargo VCS commit must equal the candidate, and its repository path must equal
the roster path. The Cargo dirty bit is recorded. This reader does not itself
prove the allowed publish-stage strip or every ordinary source member;
those remain with the existing selected package qualification owner.

Registry metadata is derived from the captured normalized manifest and its
captured README/license members. Package name/version and the complete
first-party dependency set must match the request. Renamed dependencies keep
their actual package name and explicit TOML alias. The retained upload body
uses the [Cargo registry framing](https://doc.rust-lang.org/cargo/reference/registry-web-api.html#publish): a four-byte little-endian JSON length, the
metadata JSON, a four-byte little-endian archive length, then the original
compressed archive bytes. No upload is performed by this command.

Resource bounds are 64 workspace members, 16 publishable packages, 16 MiB per
compressed archive, 64 MiB for the retained set, 256 MiB decompressed per
archive, 30,000 regular members, 16 MiB per member, and 1 MiB of upload
metadata per package. Individual manifest reads are bounded to 1 MiB;
ship-packet and stable-decision inputs are each bounded to 4 MiB. Git/Cargo
observations use the existing owned byte-capture process helper, a 30-second
deadline, bounded stdout and 16 KiB stderr. There is no new direct process
spawn site or network allowance. The actual-package fixtures use the same
helper with offline Cargo packaging and isolated temporary Git repositories.

The `ripr.release.crates_io_transaction.preparation.v1` receipt contains the
canonical request and `request_id`, manifest roster, and per-package archive,
inventory, metadata and payload identities. Ship-packet and stable-decision
bytes are hashed, not authenticated here. Later live admission must bind the
same request and retained bytes to the accepted ship inputs, current durable
authorization and package-attempt law. A supplied preparation receipt is not
a capability, qualification result, attestation or permission to publish.

## Observation

The observer issues https GET requests to three fixed hosts and holds no
credential. It refuses a request with violations before any read. For each
package it asks two independent sources about the exact version: the registry
API and the sparse index a dependent resolves through.

The installed transfer executable is resolved to an absolute path before
launch. The existing owned byte-capture process clears the child environment
without enumerating inherited values; only Windows `SystemRoot`/`WINDIR` paths
are explicitly restored on that platform. Stdin is null. Fixed arguments
disable user configuration, URL globbing and proxies, require HTTPS, and do
not follow redirects or retry. Endpoint validation admits only literal paths
on `crates.io`, `index.crates.io` and `static.crates.io`; encoded, traversing,
credential-bearing, query and fragment inputs refuse before a process starts.

Each GET has a 125-second owned-process deadline, a 32 MiB stdout limit and a
16 KiB stderr limit. Timeout, stream overflow, incomplete output, nonzero exit
or a missing valid HTTP status yields a fixed unavailable diagnostic. Raw
child stderr and HTTP response bodies do not enter transport errors. HTTP
statuses, including redirects, remain observations for the existing registry
classifier; a successful process does not turn a non-200 status into public
package evidence. The ordinary byte-capture APIs preserve their previous
environment semantics. The cleared-environment entry point is used by this
read-only consumer; it grants no write or credential authority.

| API | Index | Reported as |
| --- | --- | --- |
| 404 naming this exact crate as nonexistent | 404 for this crate’s index file | `absent` |
| 404 naming the exact missing version of this crate | Nonempty index for this crate with no line for the version | `absent` |
| Version listed | Version listed, same checksum | `present`, with the archive downloaded |
| Version listed | Not listed, or the reverse | `unavailable` |
| Version listed | Listed with another checksum | `unavailable` |
| Any other status, no answer, unparseable content, another crate or spelling, or a version listed twice, from either source | | `unavailable` |

A version listed in one source and not the other is propagation in progress.
It is neither absent nor resolvable, so it holds the transaction.

For a present version the observer downloads the archive and reports its
SHA-256 only when that hash equals the checksum both sources list. A failed
download, or bytes that differ from the registry's own checksum, leave the
hash unset, which the plan holds as ambiguous. A version is reported yanked
when either source says so.

The inventory's attempt record is always empty here. It is not a registry
fact; the upload side owns it. A plan built from this output alone therefore
cannot show `attempt_consumed`.

## Request

The request names the registry (`crates.io` only), the candidate commit and
tree, the ship-packet and stable-decision digests, and the ordered packages.
Each package has a name, a `MAJOR.MINOR.PATCH` version, the size and SHA-256
of the exact `.crate` archive, and the first-party packages it requires.

- Packages are listed in dependency order. A package may require only
  packages listed before it.
- Names are unique under the registry's own rule, which ignores letter case
  and treats `-` and `_` as the same character.
- The canonical package list must hash to `package_set_sha256`.
- Unknown and missing JSON fields are refused.

`request_id` is the SHA-256 of the request's canonical JSON, as bare lowercase
hex. The release authorization packet
([ripr#1651](https://github.com/EffortlessMetrics/ripr/issues/1651)) names that
value as its `transaction_request_id`.

## Authorization

`decide` takes an already-verified authorization. It refuses one that names
another request, or whose subjects are not exactly
`<name>-<version>.crate` with the requested SHA-256 for every package. An
upload needs the `crates_io_publish` operation. Verifying that an
already-complete set is exact needs none.

## Decision

Each call reads one fresh inventory and returns at most one step.

| Registry state of a package | Classification |
| --- | --- |
| The registry answered that the version does not exist | `absent_admitted` |
| Present, not yanked, downloaded bytes hash to the requested SHA-256 | `exact_existing` |
| Present with other bytes, or yanked | `immutable_conflict` |
| Present but bytes unreadable, unavailable, unobserved or observed twice | `hold_ambiguous` |

```text
inventory observed for another
  request, or attempt record names
  a package outside the set          -> stop inventory_rejected
any package in conflict              -> stop immutable_conflict, before any upload
any package ambiguous                -> stop registry_unavailable, before any upload
every package exact                  -> complete (nothing uploaded)
first package that is not exact:
  upload already attempted           -> stop attempt_consumed
  crates_io_publish not allowed      -> stop not_authorized
  absent                             -> publish that package
```

An upload is proposed only when every package in the set reads as absent or
exact. An unknown state can hide a conflict, so a support package is not
uploaded while the facade's state is unread. Among those, only the first
non-exact package is considered, so a dependent is never uploaded before its
dependency is public with the exact bytes. A timeout, a rate limit or index
propagation delay is `hold_ambiguous`, not absence.

The attempt record is matched by registry name, so `ripr_contract` and
`Ripr-Contract` consume the attempt for `ripr-contract`.

`attempt_consumed` means an upload was started under this authorization and
the registry still does not show the package. The outcome of that upload is
unknown, so a retry needs a successor authorization.

The plan also reports an aggregate: `nothing_published` when every package
read as absent, `publication_not_established` when no package read as public
but at least one could not be read as absent either (a registry non-answer or
a version whose bytes could not be downloaded),
`partial_publication_hold` when some package is public, with the requested
bytes or not, and the set is not exactly published, or
`package_set_published_exact`.

An inventory carries the `request_id` it was observed for. An absence carries
no bytes, so without that binding an inventory read for one version could
stand in for another.

## Driving and the receipt

`driver.rs` runs the loop: read the registry, decide, upload one package,
read again.

- Every upload is decided from a fresh read made after the previous one.
- The transport records an attempt durably before it uploads and reports the
  record with each read. The driver also keeps its own list for the run, so
  it never uploads a package twice even if the transport's record is lost.
- An upload that reports success but does not appear ends the run on the
  next read with `attempt_consumed`. It stays held on every later run under
  the same authorization.
- An upload that reports failure ends the run `write_outcome_unknown`, with
  the decision from a read made after the failure. Nothing is retried.
- A published package that cannot be read back yet holds the run with
  `registry_unavailable`. Its dependent is not uploaded. A later run resumes
  once the registry shows the exact bytes.

The receipt (`ripr.release.crates_io_transaction.receipt.v1`) carries the
outcome, the detail, every package the run attempted in order, and the last
decision with per-package states and the aggregate.

## Rehearsal

The in-memory registry in `simulate.rs` refuses a second upload of a
published name and an upload whose dependency is not published. A fault
applies to the first upload only.

| `--fault` | What misbehaves | Expected outcome |
| --- | --- | --- |
| `none` (default) | Nothing | `complete`, one upload per package |
| `publish_lost` | The upload reports success and publishes nothing | `stopped`, `attempt_consumed` |
| `publish_error_after_apply` | The upload publishes and reports failure | `write_outcome_unknown` |
| `publishes_other_bytes` | The upload publishes other bytes | `stopped`, `immutable_conflict` |
| `propagation_delay` | The published version cannot be read back on the next read | `stopped`, `registry_unavailable` |

`--resume-after <published>` starts with that many packages already public
and exact; a count above the size of the set is refused. The command exits zero only for `complete` with every package
published.

A rehearsal shows the loop and the decision core agree with each other. It
does not show that crates.io behaves like the simulated registry.

## Proof

The original transaction suite has 21 decision, observer and driver tests. One sweeps
all 144 combinations of six registry states for each of two packages and four
attempt records, and checks that an upload is proposed only for an absent,
unattempted package whose dependency is exact, while every other package
reads as absent or exact.

The decision tests use stand-in inventories. The observer tests use scripted
HTTP answers and check each row of the observation table.

The registry-process controls use a native Unix fixture executable and no
network. A child test invocation supplies synthetic ambient token/config/proxy
values; the actual `HttpsGet` consumer must clear them, preserve the exact
public response bytes and use the independently pinned argument vector. Other
controls refuse an unadmitted URL before launch, retain a 302 observation,
withhold synthetic diagnostic text, enforce both output bounds and the process
deadline, then restore a useful response. The shared process-owner control
first observes an inherited synthetic value through the existing API, then
requires its absence and the declared environment/input through the new API.
These authored controls require native execution; source review is not a
runtime pass. Their Unix execution does not establish native Windows process
or registry behavior, and no control reads a real credential.

The preparation controls add actual unpublished Cargo packages with generic
names, a glob-selected facade, inherited workspace fields, a renamed exact
support dependency and a non-publishable workspace member. They check full
roster conservation, exact original manifests, distinct normal/development
dependency features, independent decoding of the upload framing, and
unchanged captured payloads after pathname mutation. An actual committed
manifest change from the workspace path to a same-name/version Git source
must fail the origin check; restoring the path restores the complete roster.
Missing/extra/symlink archives, changed private-member manifests, omitted or
foreign origins, unsupported first-party edges and cycles refuse. Coherently
rehashed archives with altered package version, dependency requirement,
original manifest or VCS commit also refuse; restored inputs regain the
original request. Closed-reader controls cover gzip/tar boundaries, path
aliases, duplicate/link/collision entries and resource limits.

Focused native commands are `cargo test -p xtask release_crates_io_transaction`,
`cargo test -p xtask publish_rehearsal::roster` and
`cargo test -p xtask source_package_contents::retained`. The new preparation
controls require native execution through the current candidate's hosted
qualification route; source inspection and static preparation do not claim
that execution. No test publishes a fixture to a registry.

Observed against crates.io on 2026-11-22, read-only: the command reported a
published version as present with a downloaded hash equal to the registry's
checksum, and an unpublished crate as absent. Not observed: a version in
propagation, a yanked version, and whether the attempt record survives an
interrupted upload, which belongs to the upload slice.

## Live transport

`release-authority publish-crates-io` takes the same arguments as
`record-publication-start` and runs in the admitted `crates-io-publish`
environment job after that command. It writes
`<out>/crates-io-publication-receipt.json` and exits zero only when a fresh
read shows every package public with the exact bytes and that result is
recorded.

The command revalidates the live workflow event, the authenticated ship
inputs, the retained archive bytes and the reviewed crates.io route. The
transport then requires `StartedCratesIoExecution`. Its only constructor
takes the admitted event whose exact run has a durable execution start that
reports no channel activity. The authorization the decision core consumes is
derived from that packet; a supplied authorization file cannot reach an
upload. The credential named by the route, `CARGO_REGISTRY_TOKEN`, is read
after every refusal that needs none.

Each step is decided by `plan::decide` from a fresh registry read. Before an
upload starts, the transport appends an intent line to its attempt record and
syncs it. The record is `ripr-crates-io-attempts-<key>.jsonl` in
`RUNNER_TEMP`. Its key is the SHA-256 of the authorization ID and the
transaction request ID. Every read carries the recorded attempts, so the
decision core never proposes a package twice under one authorization. A
record that cannot be read, is torn, belongs to another authorization or
request, or reports an upload it never started refuses the run. It is never
treated as empty. A workflow rerun on a fresh runner cannot see the record, so
earlier uploads cannot be established. Such a rerun never uploads. It reads the
registry once and completes only when every package is already public with the
exact bytes; otherwise it is refused. A partly published set then needs a new
owner decision.

The upload sends the captured metadata-and-archive frame on stdin with one
`curl` PUT to `https://crates.io/api/v1/crates/new`. The child environment is
cleared and holds only the credential. curl's `--variable` and
`--expand-header` place it in the `Authorization` header, so it never appears
in argv or a file. Config, redirects, proxy, retry and netrc are disabled.
HTTP 200 is the only reported success. Any other answer, or no answer, ends
the run as `write_outcome_unknown`. It is never retried here.

After a reported upload, the transport rereads that package up to 30 times,
10 seconds apart, until the API, the index and the downloaded archive agree.
The next decision still comes from a full fresh read. A package that is not
readable after that wait stops the run as unavailable. It is not uploaded
again under this authorization.

A complete set is recorded on the authorization issue before the command exits
zero. See the [completion record](RELEASE_PUBLICATION_ROUTES.md#completion-record).

Not established here: a live upload to crates.io and a clean registry-only
install after publication.
