# Server Binary Rehearsal

The VS Code/Open VSX extension can self-provision only when GitHub Releases has
native `ripr` server archives and a manifest.

## Workflow

Use:

```text
.github/workflows/release-server-binaries.yml
```

Dispatch from the selected swarm branch:

```bash
gh workflow run release-server-binaries.yml --ref <candidate-branch> -f version=<candidate-package-version>
```

This read-only entrypoint calls `server-archive-qualification.yml` with the
dispatch commit's exact SHA. It builds and verifies:

```text
x86_64-pc-windows-msvc
x86_64-apple-darwin
aarch64-apple-darwin
x86_64-unknown-linux-gnu
aarch64-unknown-linux-gnu
```

Download the `ripr-server-qualification-*` Actions artifacts to inspect all
five archives, per-target checksums, manifest, `SHA256SUMS`, and the
JSON/Markdown receipt. The machine-readable receipt records the exact swarm
SHA, version, each target archive digest and resolved Rust/Cargo toolchain,
plus the Cargo.lock, workflow, manifest, and `SHA256SUMS` digests for the
source-repo handoff. Actions artifacts expire and are not public release
assets. The rehearsal manifest is schema 2 and placement-independent: it
carries relative subject names and receipt digests, not URLs. The source
release must generate its own manifest for its selected source commit and
independently verify the promoted assets. Public release creation
and asset upload belong only to `EffortlessMetrics/ripr`.

### Final native payload identity

Each target job stages the bytes that packaging is allowed to consume under:

```text
target/ripr/distribution/v<VERSION>/<target>/payload/
```

Beside that directory it writes `payload-identity.json` and
`payload-identity.md`. The strict identity binds the product, native version,
target, executable, source commit and tree, `Cargo.lock`, selected features,
Rust/Cargo toolchain, bounded runner identity, ordered payload file
paths/roles/sizes/digests, and one aggregate payload digest. Runtime
compatibility evidence is copied from `policy/distribution.toml`; it remains
`unqualified` until #4489 records measured compatibility.

`release-server-archive` archives only this staged directory. The qualification
workflow extracts the resulting archive and runs the same Rust verifier over
the extracted bytes before recording `archive_readback_verified: true` in that
target's build identity; the aggregate receipt repeats the field only after an
all-targets gate asserts every per-target readback flag. It
retains the exact JSON/Markdown identities with each target's build identity,
then requires five selected, five executed, zero failed, and zero not-run
targets before writing the aggregate receipt. This proves payload and archive
shape for the exact candidate; it does not establish a public release, wheel,
npm package, or native runtime compatibility floor.

### Native npm packages

From the same clean committed checkout, the npm producer can wrap any of the
five contracted targets' staged final payload and its producer build receipt
without publishing:

```bash
cargo xtask release-server-archive --npm-payload-dir <payload-directory> \
  --payload-identity <payload-identity.json> --producer-receipt <producer-build.json> \
  --build-identity <selected-target-build-identity.json> --qualified-archive <ripr-server-vVERSION-TARGET.tar.gz|zip> \
  --out-dir <new-output-directory>
```

The command requires the successful selected-target build identity from the
qualification workflow and its matching archive. It binds their candidate,
version, target, readback flag, workflow, archive and payload hashes to the
current checkout and producer receipt. The package name, `os`, `cpu`, `libc`
(Linux only) and executable path come from the target's row in
`policy/distribution.toml` and must match the launcher's platform map. The
command maps the flat `ripr` (or `ripr.exe`) file to the launcher's
`bin/ripr` (or `bin/ripr.exe`), writes a deterministic npm tarball,
and checks its extracted metadata, inventory, executable mode and payload
digests. It records the payload aggregate, identity and producer receipt hashes
separately from the tarball hash in `npm-native-receipt-<target>.json`. Existing
output files are not overwritten. A Windows payload carries no POSIX mode, so
only the other targets require the source execute bit. The package alone does
not establish installed channel parity, a compatibility floor or publication.
The build identity must be retained with the successful workflow run and
artifact evidence; its JSON fields alone do not authenticate their origin. If
the process is killed between the package and receipt writes, remove the
incomplete output package before retrying; a package without its receipt is not
a successful producer result.

### Native Python wheel

From the same clean committed checkout, any of the five contracted targets can
wrap its staged final payload into a platform-tagged `ripr-rs` wheel without
rebuilding or publishing. The inputs and identity binding are those of the npm
producer above, for the target named by the payload identity:

```bash
cargo xtask release-server-archive --wheel-payload-dir <payload-directory> \
  --payload-identity <payload-identity.json> --producer-receipt <producer-build.json> \
  --build-identity <selected-target-build-identity.json> \
  --qualified-archive <ripr-server-vVERSION-TARGET.tar.gz|zip> \
  --out-dir <new-output-directory>
```

The qualified archive must be named `ripr-server-v<version>-<target>.<archive>`
with the archive extension from the target's row in `policy/distribution.toml`.
The command writes `ripr_rs-<pep440>-py3-none-<wheel_platform_tag>.whl` using
the row's `wheel_platform_tag`. The wheel holds the payload executable under
`.data/scripts/` (mode 0755), the two licenses under `dist-info/licenses/`,
`WHEEL`, a `METADATA` generated from `packaging/python/pyproject.toml` and
`packaging/python/README.md`, and `RECORD`, all with fixed timestamps in a fixed
order so the same inputs give byte-identical output. `README-server.txt` is
verified as a payload notice but is not packaged. After writing, the command
re-opens the wheel and checks the exact entry set and order, RECORD digests, the
executable and license digests against the payload identity, regenerated
`WHEEL` and `METADATA`, and the script's execute mode, then writes
`wheel-native-receipt-<target>.json` with the wheel digest next to the payload,
producer, build-identity and archive digests. Existing output files are not
overwritten. This is a local wheel artifact only: it does not establish
installed-channel parity, a compatibility floor or publication.

### Whole package family in the release rehearsal

`release-server-binaries.yml` calls `package-family-qualification.yml`, which
runs both producers for every target after the five archives qualify, so one dispatch yields the complete PyPI and npm family
for the exact commit (#5378):

```bash
cargo xtask release-server-archive --packages-from <downloaded-qualification-artifacts> \
  --out-dir <new-output-directory>
```

The command reads each target's `ripr-server-qualification-<target>`,
`ripr-final-native-payload-<target>` and `ripr-server-build-identity-<target>`
artifacts, extracts the flat archive (refusing nested, hidden, duplicate or
non-regular members), and writes `wheels/` and `npm/`. Every target must
succeed; one missing, ambiguous or failing target fails the command rather than
producing a subset. The workflow then packs the launcher next to the native
packages and uploads everything as the `ripr-platform-packages` artifact.

The `package-smoke` matrix installs that artifact on each native runner
(Linux x64 on Ubuntu 22.04 for the glibc 2.34 floor, Linux ARM64, macOS Intel,
macOS ARM64, Windows x64), with no ripr on `PATH`:

- `pip install --no-index --pre --find-links wheels --report pip-report.json ripr-rs`
  from the full five-wheel directory. Before launching ripr, the verifier checks
  the selected wheel's exact filename (including the host tag), SHA-256,
  distribution name, and normalized version against the same-run native wheel
  receipt. The receipt must name the requested source, version, and target and
  bind the raw qualified payload identity bytes. The verifier separately checks
  the installed executable against that payload identity; a mismatch stops
  the smoke test even if the other checks agree;
- `npm install --offline` of the launcher tarball plus the host's own native
  package, with scripts disabled and an empty cache;
- both installed commands must print `ripr <version> (<commit>)` and run
  `ripr doctor` in a fresh Cargo project;
- on macOS, the installed binary's Mach-O minimum OS must not exceed the
  wheel tag (10.12 for Intel, 11.0 for ARM64; the rustc defaults, since the
  archive build sets no deployment target).

The wheel tags live in `wheel_platform_tag` in `policy/distribution.toml` and
are pinned by `check-release-targets`. Nothing here uploads to a registry.
Publication stays with the release operator in `EffortlessMetrics/ripr`.
The [source PyPI publisher](https://github.com/EffortlessMetrics/ripr/blob/17006048317251e29e663406ff09f02eb383cd81/.github/scripts/pypi_admission.py)
admits one `py3-none-manylinux_2_34_x86_64` wheel from a source-owned
qualification run and attempt, for an alpha, beta or release candidate. Shipping
a stable version or the five-wheel family requires a reviewed publisher change
and qualification of the exact source candidate under that contract.
The [source npm runbook](https://github.com/EffortlessMetrics/ripr/blob/17006048317251e29e663406ff09f02eb383cd81/docs/NPM_BOOTSTRAP.md)
covers one qualified Linux x86-64 native `@effortlessmetrics/ripr` tarball.
The workflow stages those exact bytes for `next`. A maintainer separately
inspects and approves the staged package before it becomes public.
For a future five-platform npm release, publish the five exact-version native
packages first, then the launcher that depends on them.

Each publisher checks which top-level workflow was dispatched on public
`EffortlessMetrics/ripr` main. PyPI requires `python-wheel-qualification.yml`.
npm requires `npm-package-qualification.yml`. The npm workflow calls the Python
workflow in the same run and attempt. Its top-level identity remains npm, so
that run cannot qualify a PyPI upload. The swarm rehearsal supplies install
evidence only. Both publishers require their own public-source run.

## Exact-candidate qualification (read-only)

Use `.github/workflows/server-archive-qualification.yml` when archive shape
must be checked before any publication decision. It requires an immutable
40-character `candidate_sha`; an optional `candidate_ref` must be exactly
`refs/tags/ripr-release-<version>-<candidate_sha>` (the grammar the Windows
packaged lane also requires) and may be lightweight or annotated,
but must resolve to the same commit. Every matrix job fetches that
SHA, builds the existing five-target server matrix, verifies the archive
checksum, extracts the flat package, and checks both the archive label and the
candidate-built binary's `--version` command, including that the requested
qualification version matches the candidate package version and that the
binary names the candidate commit. The Windows archive build links the C
runtime statically, and its job also starts the extracted `ripr.exe` in a
Windows Server Core container that has no Visual C++ runtime, where it must
print its version and report findings for a fixture (#20837). Each build job also stages its
per-archive `ripr-server-v<VERSION>-<target>.receipt.json` (schema `0.2`) beside
the archive so the manifest job can validate it. The manifest job asserts the
exact `dist` inventory (five archives, five `.sha256` sidecars, five target
receipts, the manifest, the assembly receipt and `SHA256SUMS`), asserts the
schema 2 manifest shape (`schema_version` `"2"`, `product_version`,
placement-independent `subject` and receipt binding per target, no `version`
or `url` fields), verifies `SHA256SUMS`, and emits a machine-readable and
Markdown qualification receipt.

Dispatch with the already selected candidate identity:

```bash
gh workflow run server-archive-qualification.yml \
  -f candidate_sha=<40-character-candidate-sha> \
  -f candidate_ref=<optional-refs/tags/ripr-release-version-sha> \
  -f version=<version>
```

This workflow has `contents: read`, does not call `release-upload-assets`, and
does not use `GH_TOKEN`, `github.token`, or repository secrets. When a tag is
supplied, it verifies the fixed public detail endpoint
`/repos/EffortlessMetrics/ripr-swarm/rulesets/20661783` without credentials;
the response must contain the expected ruleset id, active tag target, singleton
`refs/tags/ripr-release-*` include, empty exclude, and both update/deletion
rules. Bounded HTTP retries report status, rate-limit, and response-digest
diagnostics on every failure, then fail closed if the endpoint or shape is
unavailable. Its only writes are scoped
GitHub Actions artifacts containing the archives, manifest, checksums, and
qualification receipt. An Actions artifact is rehearsal evidence, not a
GitHub Release asset and not publication proof. The swarm
`release-server-binaries.yml` entrypoint forwards its optional `candidate_ref` input and uses this same qualification receipt;
the source repository's separate release workflow owns publication.


Packaging and manifest assembly intentionally live in Rust-first automation:

```bash
cargo xtask release-server-archive --version <VERSION> --target <target> --executable <ripr-or-ripr.exe> --archive <zip-or-tar.gz>
cargo xtask release-server-manifest --version <VERSION> --repository <owner/repo>
```

The qualification workflow orchestrates packaging and checksums. A later,
separately authorized source-repo release may publish assets named:

```text
ripr-server-v<VERSION>-<target>.zip
ripr-server-v<VERSION>-<target>.tar.gz
ripr-server-v<VERSION>-<target>.<zip-or-tar.gz>.sha256
ripr-server-manifest-v<VERSION>.json
SHA256SUMS
ripr-server-v<VERSION>-<target>.zip.sha256
ripr-server-v<VERSION>-<target>.tar.gz.sha256
```

The assembly step also retains the internal, non-publication evidence packet
`ripr-server-assembly-v<VERSION>.receipt.json`. It records the common build
identity, one validated per-target receipt/archive mapping, and the manifest
and `SHA256SUMS` digests. It is excluded from `SHA256SUMS` and is not a
release asset; downstream provenance and placement-independent subject
selection consume this evidence.


### Product identity and release placement

Archive and manifest `--version` inputs are **product versions**, such as
`0.11.0`. A channel suffix remains rejected by their canonical admission:
the same product archives and manifest must keep the same subject names at RC
and stable placements.

The existing producer commands also accept `--release-version <placement>`
instead of `--version`. This caller adapter reads the checked-out `ripr`
crate version through the existing workspace-inheritance reader, admits the
suffix-free source product, and binds the placement to that exact product.
It accepts the matching stable version/tag or `v<product>-rc.<positive integer>`
(with an optional leading `v`); leading-zero, mismatched, ordinary-prerelease,
ambiguous and missing inputs reject before producer filesystem changes.
It then calls the unchanged archive/manifest producers with the product.
This adapter is identity binding only; it grants no event or publication authority.

On the exact source checkout whose suffix-free product agrees with the selected
ship packet, the nonpublishing invocation shape is:

```text
cargo xtask release-server-archive --release-version <exact-authorized-placement> --target <target> --executable <name> --archive <zip|tar.gz>
cargo xtask release-server-manifest --release-version <exact-authorized-placement> --repository <owner/repo>
```

For product `0.11.0`, the names remain `ripr-server-v0.11.0-<target>.*` and
`ripr-server-manifest-v0.11.0.json`. Resolve the placeholder from the exact
candidate-bound ruling and ship packet; never derive it by incrementing an RC
number. See the [dated RC authority reconciliation](release/0.11.0/rc-authority-reconciliation.md).
Syntactic acceptance of a placement grants no authority or qualification.
Current development `alpha.2` metadata cannot stand in for a final suffix-free
product checkout.

The legacy `release-upload-assets` CLI stops channel-suffixed inputs **before**
calling GitHub. Repairing producer placement transport does not make that
opportunistic create/clobber uploader an RC publisher. Exact RC event authority,
validated subjects and publication transport remain #1631/#1644/#1646 work.
Existing explicit product producer invocations and stable upload behavior remain
unchanged. Do not use the publication workflow as qualification proof.

## Final server subject preparation (nonpublishing)

After accepted archive/manifest assembly, prepare the exact current upload set:

```bash
cargo xtask release-final-server-subjects \
  --version <product-version> --repository EffortlessMetrics/ripr \
  --candidate-sha <40-lowercase-hex-sha> --candidate-tree <40-lowercase-hex-tree> \
  --dist dist --out target/ripr/final-server-subjects
```

The output parent must exist and the output directory must be fresh and outside
staging. This command reads staged bytes and writes local preparation evidence;
it never invokes a signer, verifier, publication tool, or credential request.
Its receipt always states `provenance_verified=false` and
`release_upload_eligible=false`. It does not gate or authorize the existing live
publisher yet, and a prepared JSON file cannot unlock publication.

The command reuses the canonical assembler's read-only rendering to validate
the receipt set and compare the final manifest, `SHA256SUMS`, and assembly receipt
byte-for-byte. It independently hashes the files, requires the expected source
SHA/tree/repository and locked release build contract, and binds every path from
the existing uploader allowlist to an accepted role. Observed unknown, missing,
changed, nonregular, symlinked, or aliased inputs reject with bounded JSON/Markdown
observations retained before the command fails. Metadata inputs are bounded at
4 MiB each and staging at 64 entries. The stable single-link/file-identity
controls currently require a Unix assembly host, matching the Ubuntu manifest
runner; other hosts reject rather than claim an unavailable alias check. All
five configured artifact target platforms remain in the subject set.

Input consistency is limited to observed snapshots. The command takes its
initial directory snapshot before the canonical assembler reads, then takes and
compares a final snapshot after those reads and before writing any preparation
packet. These checks do not provide an atomic filesystem snapshot or resistance
to hostile concurrent filesystem mutation: paths are reopened, staging is not
locked, and changes can occur and revert between observations or occur after the
final check. Run against exclusively controlled, quiescent staging. A later
signer or uploader must independently bind the bytes it actually consumes.

The current uploader selects **twelve** public files: five archives, five
per-archive `.sha256` sidecars, one manifest, and `SHA256SUMS`. Issue #1502's
seven-subject description omits the legacy sidecars. Preparation preserves and
explicitly inventories those five additional current upload paths. Removing
them would require a separately reviewed public-subject contract change.
Build/assembly receipts and the preparation outputs remain nonpublic.

The fresh output contains `final-server-subjects.json`,
`final-server-provenance-inputs.json`, `final-server-subjects.sha256`, and
`final-server-subjects.receipt.{json,md}`. The external subject-checksum list
includes the digest of the public `SHA256SUMS` bytes without modifying or making
that public file self-referential. The machine receipt is installed last and
binds the exact raw bytes of all three preparation files through
`inventory_sha256`, `provenance_inputs_sha256`, and `subject_checksums_sha256`.
A rejected packet has only its diagnostic receipt, with those digest fields
explicitly `null` and no inventory, provenance-input, or subject-checksum file
from a successful generation. These byte commitments provide no signing or
publication authority.

This is the inventory/rehearsal portion of #1502, which remains open. The next
transition must select a reviewed full-SHA producer action, separately establish
the narrow signing/OIDC permission boundary, execute and genuinely verify every
final subject with exact repository/workflow/ref/SHA/name/digest constraints,
and make live upload require that terminal admission. Synthetic fixtures and
these preparation receipts cannot substitute for it. Replay the producer on the
eventual history-preserving #1768 integrated source head before candidate-bound
qualification; this command does not freeze or qualify that candidate.

The release-server evidence contracts are versioned independently of release
placement: per-target build receipts use schema `0.2`, the assembled manifest
uses schema `2`, and the internal assembly receipt uses schema `0.2`.
Manifest assembly accepts only per-target receipts with schema `0.2`, validates
the platform-neutral compiler release/commit identity across runner hosts, and
retains host-specific `rustc -vV` text only as per-target evidence. The
publication command selects the archives, archive sidecars, versioned
manifest, and `SHA256SUMS` explicitly; receipt files remain downstream
evidence and are never release assets.

Each per-archive `.sha256` file holds only the bare lowercase digest and a
newline, not `<sha256>  <file_name>`, so `sha256sum -c <archive>.sha256` fails
with "no properly formatted checksum lines". Check one with
`echo "$(cat <archive>.sha256)  <archive>" | sha256sum -c -` (the quickstart
snippet), or use the release's combined checksum file. The archives are flat
(members are `./ripr`, `./LICENSE-MIT`, ...), so extract into a newly created,
empty directory (`mkdir <dir> && tar xzf <archive> -C <dir>`, which stops if
`<dir>` already exists) rather than into a repository or a reused directory,
where existing files with those names would be replaced.

The current producer writes the combined checksum file as `SHA256SUMS`, which
is `sha256sum -c SHA256SUMS`-compatible (one `<sha256>  <file_name>` line per
asset). Published releases up to and including `v0.10.0` carry it under the
legacy name `checksums.txt` (same format; `v0.10.0` has `checksums.txt` and no
`SHA256SUMS`, read back from the release download URLs on 2026-11-19), so use
`checksums.txt` for the release the quickstart pins.

### RC placement and the embedded manifest digest (#3798)

The server manifest is placement-neutral per distribution generation: the
generation's manifest bytes (and archive identities) are identical on the
exact stable release and on the one public RC release of the same generation,
so one raw-byte manifest SHA-256 admits both placements. Build the RC release
from the generation's version (`release-server-manifest --version 0.11.0`),
upload those bytes to the RC tag, and upload the identical bytes to the stable
tag when it is cut.

`cargo xtask release-server-manifest` also regenerates
`editors/vscode/src/serverDescriptor.ts` with that digest, which is useful for
local rehearsals. The descriptor's authoritative source at release is the
VSIX build workflow: `release-vsix.yml` runs
`cargo xtask release-bind-server-descriptor --version <V> --manifest <file>
--manifest-sha256 <receipted digest>` before compiling, so the packaged
extension embeds the digest of the manifest actually published (the command
refuses bytes that do not match the digest, a wrong generation, anything but
a schema 2 manifest keyed by `product_version`, legacy `version` or `url`
fields, non-relative or mismatched subjects and malformed archive digests). The committed descriptor stays
empty on `main`; the digest is not derivable before the server run because
archive digests depend on the commit that would contain the descriptor.
A generation without an embedded descriptor has no fallback row: a
prerelease request's stable absence stays terminal.

The released VSIX has version `0.11.0` on both placements, so its version alone
cannot name the release candidate. `release-vsix.yml` therefore also packages the
catalog from `cargo xtask release-distribution-catalog`, with the stable tag as
the preferred placement and the exact `rc_tag` as the only fallback. The catalog
pins the same manifest digest, and a new release candidate needs a new VSIX.

An extension without such a catalog uses the version it requests. With the
descriptor embedded, a prerelease extension requests its own version
(for example `0.11.0-rc.1`) and the downloader resolves:

```text
fetch the exact stable placement v<GENERATION>/ripr-server-manifest-v<GENERATION>.json
  accepted      -> selected_stable_exact
  direct 404    -> fetch the one predeclared RC placement
                   v<REQUESTED>/ripr-server-manifest-v<GENERATION>.json
                   admitted by the same digest
                -> selected_rc_exact_after_stable_absent
  anything else -> fail closed with the original typed reason
```

A redirected 404, DNS/connect/TLS failure, timeout, 401/403, 5xx, redirect
loop, malformed or wrong-digest manifest, or a target-set identity conflict is
never absence and never falls back. No other RC, `latest` query, version
range, or mutable lookup is ever derived.

Each server archive contains:

```text
ripr(.exe)
LICENSE-MIT
LICENSE-APACHE
README-server.txt
```

## Release Proof

The last release whose proof is recorded here is `v0.7.0`, published on
May 20, 2026; 0.8.0 through 0.10.0 were published later without a proof
recorded in this file. The proof ran:

- The GitHub Release has `ripr-0.7.0.vsix`.
- The release has `ripr-server-manifest-v0.7.0.json`.
- The release has `checksums.txt`.
- The release has server archives and `.sha256` files for each supported
  target:
  - `x86_64-pc-windows-msvc`;
  - `x86_64-apple-darwin`;
  - `aarch64-apple-darwin`;
  - `x86_64-unknown-linux-gnu`;
  - `aarch64-unknown-linux-gnu`.
- The installed public loop was verified for `doctor`, `pilot`, `outcome`,
  `agent verify`, and `agent receipt`; see
  [Installation verification](INSTALLATION_VERIFICATION.md).
- Future releases must refresh the same VSIX, manifest, checksum, and
  per-target server-archive asset family before publication.

The historical `v0.3.1` release was verified on May 7, 2026:

- `ripr v0.3.1` was the public GitHub Release at that time.
- The release has `ripr-0.3.1.vsix`.
- The release has `ripr-server-manifest-v0.3.1.json`.
- The release has server archives and `.sha256` files for each supported
  target.
- The Windows archive checksum matched the manifest entry for
  `x86_64-pc-windows-msvc`.
- The extracted Windows server ran `ripr --version`, `ripr lsp --version`,
  `ripr pilot`, and `ripr outcome`.

That proof covered server archive shape for the then-current public release and
the defaults-first `ripr pilot` and `ripr outcome` public-install smoke; see
[Installation verification](INSTALLATION_VERIFICATION.md).

The historical `v0.4.0` release was verified on May 7, 2026:

- `ripr-server-manifest-v0.4.0.json`, `checksums.txt`, per-target server
  archives, per-target `.sha256` files, and `ripr-0.4.0.vsix` were present on
  the GitHub Release.
- The Windows archive checksum matched the manifest entry for
  `x86_64-pc-windows-msvc`.
- The extracted Windows server ran `ripr --version`, `ripr lsp --version`,
  `ripr pilot`, `ripr outcome`, `ripr agent verify`, and
  `ripr agent receipt`.

## Local Verification

After downloading a release asset for the current platform:

```bash
ripr --version
ripr lsp --version
```

Then install the local VSIX and open a Rust workspace, which exercises
`ripr lsp --stdio` through proper LSP framing:

```bash
cd editors/vscode
npm ci
npm run compile
npm run package
code --install-extension dist/ripr-<VERSION>.vsix --force
```

For the defaults-first release line, also run the server archive smoke from
[Installation verification](INSTALLATION_VERIFICATION.md): the extracted server
binary must report the release version and run `ripr pilot` against the checked
boundary-gap fixture.

## Notes

The extension verifies archive SHA-256 before extraction. It still keeps
`ripr.server.path` and PATH fallback for offline installs, pinned binaries, and
enterprise-managed environments.

### Exact VSIX attachment transport

`cargo xtask release-upload-vsix --tag <tag>` consumes exactly one regular
`dist/*.vsix` file and requires an existing GitHub Release. It reads the asset
inventory before deciding whether to upload, never replaces an existing asset,
and independently downloads and SHA-256 compares the resulting asset. An
existing equal asset is verification-only; conflict, unavailable inventory,
malformed inventory, upload failure, or verification failure stops the command.
The command requires explicit release approval and is never part of a local
validation recipe. Unit tests use a fake transport and make no GitHub requests.

In the `EffortlessMetrics/ripr` source repository, its `release-server-binaries.yml`
publication workflow (not present in swarm) passes the tag through
`RIPR_RELEASE_TAG` as argument data and builds the helper before supplying the publication token to the execution step.
Downloaded verification bytes remain in a uniquely named temporary directory.
This transport does not admit the final release candidate, authorize a channel,
or replace the publication-convergence work in #1489/#1646.

## Verifying release provenance

This section describes the `EffortlessMetrics/ripr` source repository only.
Its `release-server-binaries.yml` attests the twelve public files (five archives,
five `.sha256` sidecars, the manifest and `SHA256SUMS`) with GitHub build
provenance in a job that has `id-token: write` and no release write, verifies
each attestation, and only then runs the upload job. To check a downloaded file:

```bash
gh attestation verify <file> --repo EffortlessMetrics/ripr \
  --signer-workflow EffortlessMetrics/ripr/.github/workflows/release-server-binaries.yml
```

This establishes that the bytes were built by that workflow in this repository.
It does not replace the manifest and checksum checks, and a typed inventory and
receipt for the subject set remain open in #1502.
