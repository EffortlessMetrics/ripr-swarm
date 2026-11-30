# Shard verifier executable transport

`shard-verifier-artifact.py` is the unprivileged executable handoff in
`rust-test-shards.yml` (#14580). It adds no build or workflow trigger.

Shard 1 retains its stripped `xtask` and an identity document containing the
repository, run, producer attempt, actual checkout SHA and binary SHA-256.
It stages those two files in a fresh `RUNNER_TEMP` directory and passes that
exact path to the upload step; restored build-cache payloads cannot be reused.
The verifier resolves a complete same-run artifact inventory, chooses the
highest canonical positive attempt at or below its current attempt, then
re-reads that artifact by exact ID. Ambiguous, future, expired or malformed
candidates refuse; a bad newest candidate never falls back to an older one.

The ZIP is downloaded by that ID and checked against GitHub's SHA-256 digest.
Its only members must be regular `xtask` and `identity.json` files. The producer
identity and binary digest must agree before launching from a fresh private
directory under `RUNNER_TEMP`, outside the checkout. The selected artifact ID,
name, digest, producer attempt and verification attempt are retained in
`verifier-artifact.json`. Temporary executable bytes are cleaned on ordinary
success and failure. Abrupt runner loss relies on hosted-runner disposal.

The verifier job alone has `actions: read` for artifact metadata/downloads,
within the existing routed caller's read permission. It has no App token or
write authority. `GH_TOKEN` and `GITHUB_TOKEN` are removed from the launched
binary's environment. The rest of the existing job context remains unprivileged.

This validates transport identity, not trustworthy candidate behavior. A G
candidate can change its own code. Never use this executable in a privileged
finalizer or take its receipt as independent proof of G. The controller's
source binding and authoritative producer job/attempt supersession remain
#14500 responsibilities. In particular, missing newer artifacts do not prove
that a newer producer never failed or was cancelled. Current attempt is
reobserved before launch, but this is not an atomic finalization transaction.

Earlier-attempt reuse is supported only when that artifact has the identity
format above. Old-format or expired artifacts fail closed: rerun the producer
through the normal authorized route instead of falling back to arbitrary files.
The changed workflow is itself an existing shard evidence input, so mixed old
and new producer generations do not silently qualify.

Run the Linux command-entry/ZIP controls with:

```sh
python3 tools/ci/test_shard_verifier_artifact.py -v
cargo test -p repo-policy --test shard_verifier_artifact
```

The Python suite executes the actual workflow producer and launch blocks against
inert marker executables, real ZIP archives, and a fixture GitHub API. It covers
valid selection, reuse, candidate shadows, missing/ambiguous/nonregular members,
wrong identities/digests, current-attempt replacement, failure propagation and
cleanup. A restored `target/xtask-binary` fixture remains untouched across two
producer executions, each of which emits a distinct fresh payload path. The regular
Linux repo-policy test invokes the same suite. These are
local transport controls, not observed hosted downloads or queue qualification.

## Landed dependency seed

`dependency-seed.py` (#7827) adds an opportunistic reader and a producer inside
the already required hosted shard jobs. It never supplies workspace binaries,
test executables, source trees, incremental state, credentials or test receipts.
Both serialized Cargo preparation commands, both full nextest partitions, their
complete/disjoint verifier and every other required gate still run.

The reader leaves any existing target directory untouched. An exact compatibility
key includes Rust and Cargo versions, the hosted image, canonical workspace and
Cargo-home paths, build environment, tracked Cargo manifests/locks/configuration,
and the reader/workflow/native-qualification generations. This first version
supports Cargo 1.95 on Linux's existing `target/debug` layout. There is no prefix
or cross-platform fallback. Product source alone may change without changing the
key; Cargo must still rebuild changed workspace units. Effective ancestor and
Cargo-home configuration is also hashed. Custom compiler and wrapper indirection
is refused, including environment and Cargo configuration, because a path string
alone cannot identify changed executable contents.

Artifact names only locate candidates. Before importing anything, the reader
uses the existing native qualification identity/job/Result validators, requires
the producing merge-group commit to be an ancestor of current main, checks its
current complete successful initial attempt and full hosted shards, and resolves exact
artifact metadata/digest. It rechecks those facts after download and before
atomic no-replacement promotion. The existing current-main `observe()` fence is
unchanged. API failures, unsupported generations, incomplete jobs, unknown
ancestry, superseded attempts, invalid payloads and concurrent target creation
all disclose a miss and retain the ordinary cold build.
Only attempt 1 can upload a seed; a later green rerun cannot make its earlier
artifact eligible or suppress a replacement.

Discovery reads at most 20 matching locators and one inventory of up to 100
commits at a freshly checked main anchor. That inventory is only a search hint:
it filters out newer unlanded uploads before the limit of three complete native
validations. Every selected artifact must still pass the unchanged ancestry,
workflow, App, attempt, job, digest and post-download checks. Forged or stale
hints cannot replace those checks. A fourth, landed artifact behind three
unlanded uploads is exercised through a validated payload restore. A producer
outside either first page, API failure or unavailable hint still discloses a
bounded cold miss. Writer presence alone does not establish continuity under
concurrent queue load; acceptance requires a distinct compatible full group to
report an actual validated hit and pass.

Only shard 1 of merge-group attempt 1 may produce. After a cold build it freezes
units identified by Cargo's actual JSON messages and locked metadata as crates.io
registry dependencies, before tests can modify runtime state. Explicit library,
proc-macro and dependency build-script units retain their opaque fingerprint,
regular-file bytes, modes and nanosecond timestamps. Workspace/path packages,
namespace collisions, links and unknown layout refuse. The successful shard
uploads its immutable candidate after required work; consumers additionally
require the complete native group to succeed and land. PRs never produce seeds,
and ordinary Actions cache save guards stay unchanged.
The native workflow contract permits soft errors only in the four exact seed
transport/observation steps in `jobs.rust-test-shard.steps`. It parses their
ownership and complete bodies, requires restore/build/freeze/observation/test/upload
order, and rejects duplicates, soft errors in another job, moving an unchanged
step to the verifier, and moving native proof into an optional step.

After local compatibility inspection, the reader has one 90-second deadline
across native reads, download, hashing and decompression. A two-minute step
ceiling covers the complete invocation. The download child has an OS file
size limit. Before the ZIP parser allocates its inventory, the end records must
describe exactly two entries and at most 4 KiB of central-directory bytes. The
protocol accepts ordinary ZIP or fixed-size ZIP64 end records, no archive comment,
and stored/deflated entries. Before parsing, decompressed TAR bytes are capped by the manifest's
exact size, the 1.5 GiB ceiling and bounded framing overhead. Only regular entries
and single per-file PAX path/timestamp headers of at most 2 KiB are admitted;
global, chained, sparse, extra and trailing nonzero data refuse. The producer gets
a two-minute freeze step and one-minute upload step, 512 MiB compressed/1.5 GiB
total expanded TAR, 20,000 regular members and one-day retention. The producer
reserves 1 MiB inside the unchanged 512 MiB complete-download cap for the two-file
ZIP envelope, including level-0 deflate framing and ZIP64 records.
For an ordinary discovery/API/transport miss, it rechecks discovery before
freezing and skips production if qualified compatible metadata appeared.
An actual downloaded-payload validation refusal records the exact artifact ID
and digest in the read receipt. That refusal allows a bounded cold replacement
without a metadata-only veto, even from a different locator: two bad payloads
cannot indefinitely suppress a fresh seed. A valid concurrent arrival can cause
duplicate production in this case; `production_selection=replace_rejected_payload`
discloses that extra work. Transient API/download failures do not assert a bad
payload and retain the ordinary recheck. Recognized ZIP/gzip/deflate format
failures retain the refusal receipt; programmer failures are not generalized
into payload evidence.
Receipts remain under the existing build-metrics artifact root. A report over the
already-produced Cargo JSON prints fresh/rebuilt compiler-artifact record counts
separately for each phase and for registry/workspace/other packages. Unavailable
or unsuccessful messages are explicit; records are not summed across phases or
represented as saved minutes. Reporting invokes no Cargo or API work and cannot
replace the native build exit. The shard token
has read-only contents/actions/checks permissions; Cargo children lose token
environment variables. No schedule, warmer, settings change or extra job is
introduced. A cache observation is never qualification authority.

```sh
python3 tools/ci/test_dependency_seed.py SourceControls CompatibilityControls WorkflowControls ArchiveControls NativeFactsControls -v
cargo test -p repo-policy --test dependency_seed
```

The second command also requires real Cargo to compile small locked registry
dependencies, including a build script, round-trip only those units, change the
workspace program and rebuild. A private Cargo home is recreated at the same
path from only the root lockfile's exact already-downloaded crate archives and
sparse-index records, before the first Cargo command. Cargo itself unpacks fresh
registry sources before each build, with final and intermediate output bound to
the owned target. It
checks fresh registry artifacts, unchanged build-script output times, a non-fresh
workspace binary and its changed output. The shared Cargo home is read-only.
Missing Cargo is a failure, not a skipped discriminator. This local control uses
the same canonical paths and runner; it cannot by itself establish cross-run continuity. That
claim additionally needs a successful landed producing G and a distinct compatible
full G that reports a validated restore and passes the unchanged required suite.
Retain producer bytes/time, reader time, Cargo freshness and complete raw job
minutes, including failed attempts, before claiming net savings.
