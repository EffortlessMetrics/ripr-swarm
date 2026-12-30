# Installation Verification

Use this checklist for `release/install-polish` and for every release that
claims the defaults-first operator loop.

The install promise is:

```text
cargo install ripr
ripr pilot
# add one focused test
ripr outcome --before <before.repo-exposure.json> --after <after.repo-exposure.json>
ripr agent verify --before <before.repo-exposure.json> --after <after.repo-exposure.json> --json
ripr agent receipt --verify-json <agent-verify.json> --seam-id <seam_id> --json
```

`cargo install ripr` installs the latest published release,
[0.10.0](https://github.com/EffortlessMetrics/ripr/releases/tag/v0.10.0), whose
[versioned instructions](https://github.com/EffortlessMetrics/ripr/blob/v0.10.0/README.md)
describe that workflow. The 0.11.0 steps in this checklist apply only after
0.11.0 is published and verified; until then, do not expect 0.11 development
behavior from an unversioned `cargo install ripr`. To verify a specific
release, pin it as in the Public Cargo Install Proof below.

`ripr init` may materialize repo policy, but it must not be required for the
first useful CLI, editor, or CI experience.

## Last Recorded Release Proof

`ripr` 0.8.0 (2026-06-02), 0.9.0 (2026-06-11), and 0.10.0 (2026-06-15) were
published to crates.io and GitHub Releases after 0.7.0; their post-publish
proof is not recorded in this file. The last release whose proof is recorded
here is 0.7.0.

The `ripr 0.7.0` release was published and verified on 2026-05-20. The
verified public loop covers `ripr first-pr`, zero-config `ripr pilot`,
`ripr outcome`, `ripr agent verify`, `ripr agent receipt`, saved-workspace
editor actions, first-run/start-here guidance, operator cockpit status,
swarm repair-loop planning, and generated non-blocking CI artifacts.

Post-publish proof covered:

- crates.io serving `ripr 0.7.0`;
- public `cargo install ripr --version 0.7.0 --locked`;
- installed CLI smoke for `doctor`, `first-pr --help`, `first-pr`, `pilot`,
  `outcome`, `agent verify`, and `agent receipt`;
- GitHub Release `v0.7.0` with VSIX, server manifest, checksums, and all
  supported server archives (Windows, Linux x86_64/aarch64, macOS
  x86_64/aarch64);
- VS Marketplace serving `EffortlessMetrics.ripr@0.7.0`;
- Open VSX serving `EffortlessMetrics.ripr@0.7.0`.

Release execution also verified the Windows server archive checksum, the
downloaded VSIX package version, marketplace listing routes, and the
public-copy boundary. Isolated marketplace install smoke remains useful
post-release hygiene, but the 0.7.0 public availability claim is already
verified by the release closeout.

## Post-Publish Registry Proof

After the maintainer publishes, dispatch the `Published install matrix`
workflow with `release_version` set to the release (for example `0.11.0`). Every
crates.io, PyPI and npm cell must install that exact version and report
`ripr <version>`; PyPI and npm cells on non-Linux-x86-64 platforms remain
documented gaps. Then run `cargo xtask install-receipt --cells <matrix-dir> --run-id
<matrix-run> --cells <archive-dir> --run-id <archive-run> --write` (the archive
cells come from a `first-run-archive.yml` run) and keep the receipt with the release closeout. This proves the
registries serve the announced version; GitHub Release archives, the VSIX and
the marketplaces are verified by the steps below.

## Next Release-Candidate Proof

Use this section for the next unreleased line. Until the maintainer tags,
publishes, and verifies new public artifacts, do not claim crates.io, GitHub
Release, VS Marketplace, or Open VSX availability for that next version.

Pre-publish proof should record:

- local package and publish dry-run success;
- packaged-crate-installed `ripr --version`, `ripr --help`, and `ripr doctor`;
- an external Cargo fixture (including a path with spaces) exercised by the
  installed binary for `check --write-artifact`, exact `diff`, typed `explain`,
  typed `context`, and bounded `pilot`, with the resulting packet and summary
  retained in a platform receipt;
- generated CI dry-run with start-here/advisory gate boundaries;
- VSIX packaging success;
- one external-adopter smoke showing an installed binary can find one Rust
  repairable gap, produce a bounded packet or no-action state, add one focused
  proof outside `ripr`, and verify static movement.

The release-readiness gate writes
`target/ripr/release-readiness/packaged-cli-journey-<os>.json` for each
platform that runs it. The receipt records the packaged binary, independent
fixture base/head identities, and executed commands. The readiness check
reports retained JSON artifacts alongside the receipt. A Windows-only or
Linux-only receipt is not a cross-platform qualification: the release handoff
must name the missing platform when the other hosted lane has not run.

The installed binary's identity probe is intentionally narrower than every
other CLI command: `ripr --version` and `ripr -V` must exit 0 and emit exactly one line,
`ripr <package version> (<commit>)`, on stdout, with empty stderr. The commit is
the full commit id the binary was built from, with `-dirty` appended when the
crate sources (`src/`, `Cargo.toml`, `build.rs`) or the repository-root
Cargo inputs (`Cargo.toml`, `Cargo.lock`, `.cargo/`) differed from it. A packaged
crate (crates.io, `cargo install ripr`, an unpacked `.crate`) takes the commit
from the `.cargo_vcs_info.json` that `cargo package` records; a build from a Git
checkout takes it from that checkout. A release-profile build always names the
checkout's current commit. A clean dev or test build names the commit it was built at, and
is re-stamped only when Cargo rebuilds it, for example because one of those
inputs changed on disk (#19433). After commits that change none of them it
still names the earlier commit, whose inputs are the same. After an amend or a
rebase that commit may no longer be on any branch. `touch crates/ripr/build.rs`
re-stamps the build at the current commit.

A build that is neither a packaged crate nor a Git checkout prints the bare
`ripr <package version>`, so a candidate with no commit is visibly
unidentified rather than guessed. `ripr doctor` reports the same line together
with the running executable and the first `ripr` on PATH, and warns when that
PATH entry is Cargo build output (`target/<profile>/`) or a different binary.
The top-level version flag takes precedence over leading help, JSON, and
verbose-looking flags; it must not print help, parse repository configuration,
analyze a workspace, or write artifacts. Command-local version contracts, such
as `ripr lsp --version`, remain distinct. This is a package identity check,
not release qualification.

## Previous Release Proof

The `ripr 0.5.0` release was published and verified on 2026-05-10. The
verified public loop covered zero-config `ripr pilot`, `ripr outcome`,
`ripr agent verify`, `ripr agent receipt`, saved-workspace editor actions,
operator cockpit status, and generated non-blocking CI artifacts.

Post-publish proof covered:

- crates.io serving `ripr 0.5.0`;
- public `cargo install ripr --version 0.5.0 --locked`;
- installed CLI smoke for `doctor`, `pilot`, `outcome`, `agent verify`, and
  `agent receipt`;
- GitHub Release `v0.5.0` with VSIX, server manifest, checksums, and all
  supported server archives (Windows, Linux x86_64/aarch64, macOS
  x86_64/aarch64);
- VS Marketplace serving `EffortlessMetrics.ripr@0.5.0`;
- Open VSX serving `EffortlessMetrics.ripr@0.5.0`.

## Older Release Proof

The `ripr 0.4.0` release was published and verified on 2026-05-07. The
verified public loop covered zero-config `ripr pilot`, `ripr outcome`,
`ripr agent verify`, `ripr agent receipt`, saved-workspace editor actions,
operator cockpit status, and generated non-blocking CI artifacts.

Post-publish proof covered:

- crates.io serving `ripr 0.4.0`;
- public `cargo install ripr --version 0.4.0 --locked`;
- installed CLI smoke for `doctor`, `pilot`, `outcome`, `agent verify`, and
  `agent receipt`;
- GitHub Release `v0.4.0` with VSIX, server manifest, checksums, and all
  supported server archives;
- Windows server archive checksum matching the manifest;
- extracted Windows server smoke for `ripr --version`, `ripr lsp --version`,
  `pilot`, `outcome`, `agent verify`, and `agent receipt`;
- VS Marketplace serving `EffortlessMetrics.ripr@0.4.0`;
- Open VSX serving `EffortlessMetrics.ripr@0.4.0`;
- isolated VS Code install smoke from VS Marketplace and from the Open VSX
  VSIX download.

## Pre-Publish Local Proof

Run these before publishing:

```bash
cargo package -p ripr --list
cargo xtask publish-dry-run   # packages from the publish stage (docs/RELEASE.md, Crate tarball contents)
```

The authoritative packaged-crate install proof is produced by
`cargo xtask release-readiness --version 0.11.0`. It packages the requested
crate, extracts it outside the source checkout, installs from that extracted
source, compares the installed binary with the workspace build, and exercises
`ripr doctor --root <external-fixture> --json`. It then runs the installed
binary against an independent Cargo/Git fixture for `check`, exact `diff`,
`explain`, `context`, and bounded `pilot`, retaining the check artifact,
agent-seam packet, pilot summary, and platform receipt. The path-install smoke
below is supplemental operator-loop coverage and must not be used as a
substitute for that package-boundary receipt.

Install from the checked-out package into a local temp root and exercise the
operator loop with checked examples. The checked fixture is only the repeatable
release smoke input; the installed binary must not depend on the `ripr` source
checkout for normal use.

```bash
cargo install --path crates/ripr --locked --root target/ripr/install-smoke-path --force
target/ripr/install-smoke-path/bin/ripr --version
target/ripr/install-smoke-path/bin/ripr first-pr --help
target/ripr/install-smoke-path/bin/ripr pilot \
  --root fixtures/boundary_gap/input \
  --out target/ripr/install-smoke-path/pilot
target/ripr/install-smoke-path/bin/ripr outcome \
  --before fixtures/boundary_gap/calibration/before-targeted-test.repo-exposure.json \
  --after fixtures/boundary_gap/calibration/after-targeted-test.repo-exposure.json
```

On Windows, use `target\ripr\install-smoke-path\bin\ripr.exe`.

The checked `fixtures/boundary_gap/calibration/*.repo-exposure.json` snapshots
predate the RIPR producer envelope, so `ripr outcome` reads them (with a
warning) but `ripr agent verify` rejects them as non-canonical. Exercise
`agent verify` and `agent receipt` through the real loop instead: run
`ripr agent repair --phase before` on a pilot seam, add the focused test,
then run the `ripr continue ... --attempt` command it prints. Both artifacts must live under
`--root`; two identical snapshots exit 3 (no repository movement) by design.

Run the generator self-pin smoke with the binary built from the release commit
(#5245). `init --ci github` pins its own version only when
`LATEST_RELEASED_VERSION` in `crates/ripr/src/cli/commands/init_workflow.rs` has
been bumped with the package version; a forgotten bump makes the released binary
warn and pin the previous release. `release-readiness` checks that constant from
source (`init-pin-version`); `cargo xtask release-readiness` runs the same
assertions as the `init-generator-self-pin` check on the release commit.

```bash
version=0.11.0
smoke=target/ripr/install-smoke-path/init-pin
rm -rf "$smoke" && mkdir -p "$smoke" && git init -q "$smoke"
printf '[package]\nname = "init-self-pin"\nversion = "0.0.0"\nedition = "2024"\n' > "$smoke/Cargo.toml"
target/ripr/install-smoke-path/bin/ripr init --ci github --dry-run \
  --root "$smoke" > "$smoke/stdout.txt" 2> "$smoke/stderr.txt" &&
  test ! -s "$smoke/stderr.txt" &&
  ! grep -q 'is unreleased' "$smoke/stdout.txt" &&
  grep -q "ripr/.github/actions/ripr-check@v$version\$" "$smoke/stdout.txt" &&
  grep -q "^          version: $version\$" "$smoke/stdout.txt" &&
  echo "init self-pin smoke: pass" || { echo "init self-pin smoke: FAIL" >&2; false; }
```

The step passes only when the dry run exits 0, prints no unreleased-generator
warning on stderr, and pins `$version` in the rendered workflow. On a binary
whose constant was not bumped it fails at the stderr check, because the warning
is non-empty. The `Cargo.toml` matters: `init` also warns about a root with
nothing to analyze, which would fail the same check on a correct binary. To
disprove the check, build a scratch binary from the release commit with
`LATEST_RELEASED_VERSION` reverted to the previous release and confirm the step
fails; do not commit that revert. This step applies to the
release commit only: a development build is expected to fail it.

Also confirm the generated CI and editor first-run front doors before release:

```bash
cargo xtask release-readiness --version 0.11.0
```

The readiness report must show that generated GitHub CI includes `#### First-run
status`, `missing_start_here`, `ripr/reports/start-here.md` in the `ripr-reports` artifact, and
the `ripr first-pr` safe next action; it must also verify that the VS Code manifest contributes `ripr: Start Current Repair`.

## Public Cargo Install Proof

After publishing to crates.io, run the same smoke from an isolated install root.
Use the version being verified so an older cached or latest crate cannot mask a
release mistake:

```bash
cargo install ripr --version 0.11.0 --locked --root target/ripr/install-smoke-cratesio --force
target/ripr/install-smoke-cratesio/bin/ripr --version
target/ripr/install-smoke-cratesio/bin/ripr first-pr --help
target/ripr/install-smoke-cratesio/bin/ripr pilot \
  --root fixtures/boundary_gap/input \
  --out target/ripr/install-smoke-cratesio/pilot
target/ripr/install-smoke-cratesio/bin/ripr outcome \
  --before fixtures/boundary_gap/calibration/before-targeted-test.repo-exposure.json \
  --after fixtures/boundary_gap/calibration/after-targeted-test.repo-exposure.json
```

The installed version must be the release being verified. If crates.io still
serves an older version, the defaults-first public install is not verified.
The fixture paths are for this repository's release smoke; a user should be
able to run the same commands against any Rust/Cargo workspace without checking
out the `ripr` source.

## GitHub Release Server Proof

After the server-binary workflow runs for the release tag, verify that the
GitHub Release has:

```text
ripr-server-manifest-v<VERSION>.json
SHA256SUMS
ripr-server-v<VERSION>-x86_64-pc-windows-msvc.zip
ripr-server-v<VERSION>-x86_64-unknown-linux-gnu.tar.gz
ripr-server-v<VERSION>-aarch64-unknown-linux-gnu.tar.gz
ripr-server-v<VERSION>-x86_64-apple-darwin.tar.gz
ripr-server-v<VERSION>-aarch64-apple-darwin.tar.gz
ripr-server-v<VERSION>-<target>.(zip|tar.gz).sha256   (one bare-digest sidecar per archive)
```

Releases up to `v0.10.0` name the combined checksum file `checksums.txt`
instead of `SHA256SUMS`.

Then download the archive for the current platform, verify the SHA-256 from the
manifest or sidecar checksum, extract it, and run:

```bash
ripr --version
ripr lsp --version
ripr pilot --root fixtures/boundary_gap/input --out target/ripr/release-server-smoke/pilot
ripr outcome \
  --before fixtures/boundary_gap/calibration/before-targeted-test.repo-exposure.json \
  --after fixtures/boundary_gap/calibration/after-targeted-test.repo-exposure.json
```

The VS Code extension relies on these assets for first-run self-provisioning.

## VS Code Package Proof

Package the extension from the repository root:

```bash
npm --prefix editors/vscode run package
```

The VSIX version must match `editors/vscode/package.json`. Before publishing the
extension, confirm that the matching GitHub Release server manifest is already
available. The extension resolves the server in this order:

```text
ripr.server.path
bundled server binary, if present
downloaded cached server binary
ripr on PATH, when ripr.server.version is empty, autoDownload is on and it is not older than the expected version
verified first-run download from GitHub Releases
ripr on PATH, as the fallback when the download fails or a version is pinned
actionable error
```

Normal editor installs should not require `cargo install ripr`; that remains a
fallback for offline, pinned, or controlled environments.

## Known Limits

These limits are intentional for the defaults-first release:

- no runtime mutation execution by default;
- no CI blocking by default;
- no runtime mutation outcome language in static outputs;
- no unsaved-buffer analysis overlays by default;
- no automatic Rust or Cargo installation in the editor extension;
- no platform-specific VSIX packages with bundled native binaries yet.
