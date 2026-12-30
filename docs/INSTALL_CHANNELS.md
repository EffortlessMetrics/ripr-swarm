# Install channels

Status of every way a developer can get `ripr`, observed 2026-10-04 against
public registries, plus the reversible preparation for 0.11. Nothing here
publishes, tags or submits anything; each outward step names who must act.

## Upgrading from 0.10 to 0.11

This is the **development upgrade guide**, not an announcement that 0.11 has
been published. Use the installation instructions for the exact release or
candidate you selected; the dated channel inventory below is not an instruction
to install an unavailable version. Installing a registry package does not
install the current development checkout.

### Confirm which binary and repository you are using

Record the old version before replacing it, then check the new installation:

```bash
ripr --version
```

Check the resolved executable with `command -v ripr` in Bash, or
`Get-Command ripr -All` in PowerShell. Multiple Cargo, npm, Python, or manual
installations can leave an older executable first on PATH. An alpha or RC
installation is not the stable release merely because it belongs to 0.11.

In the repository being upgraded, preserve existing work and configuration
before regenerating anything:

```bash
git status --short
ripr doctor
ripr check --help
```

Keep a copy of custom workflow/configuration files, including untracked files;
Git cannot recover an untracked file it never stored. `doctor` is a setup and
migration diagnostic, not proof that tests pass or that all findings are sound.
Do not remove the repository's toolchain pin to install RIPR; source-install
compiler requirements and the project's own verification toolchain are separate.
A source install of 0.11 compiles a bundled C library, so it needs a C compiler;
0.10 needed only a linker. The prebuilt archives need neither.

### Refresh generated CI without resetting configuration

For a repository already using generated GitHub Actions, first inspect the
0.11 generator's replacement plan:

```bash
ripr init --ci github --force --dry-run
```

If the preview pins ripr 0.10.0 and calls `ripr reports ci-packet`, stop
here and keep your existing workflow. The 0.10.0 CLI rejects that command.
When a compatible release is available, install it and repeat the preview.

With a compatible pin, preserve your workflow customizations, then refresh:

```bash
ripr init --ci github --force
git diff -- ripr.toml .github/workflows
```

With `--ci`, this refresh keeps an existing `ripr.toml` and replaces the
generated workflow. **Do not substitute bare `ripr init --force`: that can
reset configuration customizations.** Reapply intentional workflow edits and
review the diff before committing. See [CI](CI.md).

### Upgrade CI and every teammate before changing shared files

Move CI and all teammates to 0.11 first. Only then add settings that are new in
0.11, replace suppression IDs or re-create the baseline. 0.11 reads the files
0.10 left, but 0.10.0 cannot read everything 0.11 writes:

- **Settings.** 0.10.0 exits `2` on keys it does not know, such as
  `[analysis] base_ref`, `[lsp] diagnostic_profile`, `[languages.python]` or the
  `javascript` language name. It names the key.
- **Suppressions.** A Rust suppression with a 0.11 ID matches nothing in 0.10.0,
  so the finding comes back there.
- **Baseline.** 0.11 records only the gaps it still reports, so the 0.10.0
  `baseline-check` gate blocks on older gaps missing from it. The 0.10 baseline
  keeps working in 0.11.

### Re-select the diff and review suppressions

Use the installed `check --help` (`check --help --all` lists every option) and
[quickstart](QUICKSTART.md) to select the
intended working-tree, staged, or committed comparison. Select `--base REF`
when an explicit existing Git ref is required; do not assume an old invocation
and the new default cover the same edits. Check the reported scope and files
before interpreting findings. An empty or limited analysis is not a clean bill
of health.

Run a fresh analysis before changing old suppressions or baselines. A 0.10
Rust `finding_id` no longer identifies the current finding: 0.11 hashes the
parsed expression instead of the whole changed line, so the id's last segment
changes (for the boundary example, `8390dd91` under 0.10.0 and `c80557eb`
under 0.11). A plain `ripr check` reports that it found
`.ripr/suppressions.toml` and did not apply it. Apply the policy to see the
migration warning. It names the current id for a stale 0.10 entry only when
the analyzed diff contains the finding that entry used to match; an entry
whose finding is not in this run gets the plain unmatched warning:

```bash
ripr check --suppression-policy .ripr/suppressions.toml
```

Where the warning supplies a replacement, inspect the current finding and
suppression reason before adopting that ID. Unmatched old selectors do not suppress a new
finding; do not copy IDs from examples, mass-replace IDs, or broaden the policy
just to reproduce an old count. Stricter evidence checks can legitimately
change classifications. Review any adopted gate baseline and policy against
the new evidence. See [configuration](CONFIGURATION.md).

### Regenerate packets and retain old receipts as history

Regenerate the start-here/first-PR packet with the new binary, using
`ripr first-pr --help` and its current printed instructions. Follow the new
packet's root, scope, selected ID and continuation commands; do not reuse a
0.10 command merely because its output path still exists.

A receipt written by 0.10 does not record the repository HEAD. Check it with
the gap id it was written under, replacing `GAP_ID`, or by file, replacing
`PATH` with the receipt (0.10 wrote it under `target/ripr/receipts/`, named by
the raw gap id, with a directory for every `/` in the id):

```bash
ripr receipt check --gap 'GAP_ID'
ripr receipt check --path PATH
```

`--gap` finds the 0.10 receipt only under the exact id it was written with,
and only when no 0.11 receipt exists for that id; a current receipt is checked
first, so use `--path` to check the 0.10 file beside it.
ripr does not translate ids: for one gap, `ripr check --format json` prints a
path-shaped id (`gap:rust:src/lib.rs:...`) and `--format repo-exposure-json`
prints a hashed id (`gap:4b5fdc1a2a157b0d`). If `--gap` reports the receipt as
not found, pass the file with `--path`.
Either rejection (exit `2`) prints the `ripr receipt write` command, with the gap
id, verify command and output path filled in, that writes a current receipt.
The printed `--out` is the old receipt's own path, so running the command as
printed replaces the 0.10 file. Copy the old receipt elsewhere first, or change
`--out`, to keep it as history. Rerun the verify command, then run the command
with the status you observed.

When a receipt is rejected for predating HEAD binding, follow the diagnostic's
fresh verification/receipt route. **Do not add a HEAD field or change a version
string in the old JSON to make it pass.** Retain the original as historical
evidence, and create a current receipt from current inputs. A repair attempt
from another build may need a new before/edit/after transaction rather than a
resume. Use the [command guide](COMMAND_HIERARCHY.md) and the printed recovery
route; finding IDs, seam IDs and attempt IDs are not interchangeable.

Keep actual project test execution separate from static before/after movement.
A receipt saying static evidence improved does not, by itself, say the focused
test ran or passed. Preserve failed, not-run and unsupported states rather than
rewriting them as successful verification.

### Update scripts that read exit codes, JSON or text

A CI step, hook or agent wrapper written against 0.10 can need a change even
when the repository itself does not. Check these in order; the
[release notes' upgrade notes](releases/0.11.0-release-notes.md#upgrade-notes)
list every case with its old and new value:

- **Exit codes.** 0.10 exited `0` or `2`; 0.11 adds `3` for a completed run
  that reached a blocking decision or typed refusal (`ripr gate evaluate`,
  `ripr doctor` with a failed check, `ripr reports ci-packet` on a blocked
  gate). An oversized diff in which at least one changed file fits its
  language's changed-line limit now degrades to a partial run that exits `0`
  instead of refusing with `2`; a diff with no file that fits, or one past the
  language-neutral parse or index guards, still refuses with `2`. Branch on `0`/`3` for completed runs and keep
  `2` for runs that could not complete; `docs/EXIT_CODES.md` is the contract.
- **Schema versions.** Several JSON documents moved (for example
  repo-exposure 0.3 to 0.5 and agent receipt 0.3 to 0.5). A consumer that pins
  an exact `schema_version` must accept the new value; `ripr check` JSON stays
  0.2 with additive keys.
- **Identities.** A compound Rust predicate's gap id now names its one changed
  comparison, and `ripr baseline create` no longer uses `path:line:class` as
  primary identity. Re-create or migrate baselines
  (`ripr baseline update --migrate-legacy-identities`) and re-check
  suppressions keyed on gap ids.
- **Artifact paths.** Report commands such as `ripr receipt write`, `ripr
  baseline create` and `ripr zero status` write default and relative outputs
  under the workspace root, where 0.10 wrote them under the current directory.
  `ripr receipt write` prints JSON only with `--json`.
- **Severity.** Some findings that ripr treats as possible rather than confirmed
  gaps, such as one whose test link it could not confirm, are a GitHub `notice`
  and a SARIF `note` instead of a warning. GitHub annotation titles now end
  in `(ripr <class>)` instead of reading `ripr <class>`. The generated
  workflow uploads only findings ripr judged to be a gap to code scanning.
- **Text.** Human output says "check" where it said "discriminator", and
  `ripr check -v` prints `mode = draft; scope = worktree`. Prefer `--format json`,
  `--format agent` or `--format missed-txt` over matching human text.

### Let incompatible caches miss; check editor overrides

The first analysis after a build/cache identity change can be cold. Let RIPR
reject incompatible cache entries and recompute them; do not copy old cache
identity fields into a new build or delete the whole `.ripr` directory, which
can also contain policy and retained evidence. For a cache-specific diagnostic,
inspect `ripr cache --help` and use only the scoped recovery it documents.
No universal install-time or warm-analysis speed is promised by this guide.

In VS Code, check the installed extension and the server version/path shown in
RIPR's status/output. Updating the CLI does not update the extension, and an
explicit `ripr.server.path` or `ripr.server.version` keeps selecting the server
it names. The 0.11 extension refuses a 0.10.0 server, so ripr's editor features
stop until you update that binary or version, or clear the setting. A 0.10.0
`ripr` on `PATH` is passed over for the automatic download; it stops the editor
features only when `ripr.server.autoDownload` is off or the download fails. The
0.11 extension forwards `ripr.seamDiagnostics` and `ripr.diagnosticProfile` to the
server only when a VS Code settings layer sets them, so `ripr.toml`
`[lsp] seam_diagnostics = false` applies again. Check explicit
user, workspace and folder settings when `[lsp]` configuration appears ignored;
an explicit editor setting still overrides repository configuration. Preserve
Workspace Trust and digest verification rather than disabling them to force an
installation. See [editor setup](EDITOR_EXTENSION.md).

The upgrade is ready for use when the intended binary and scope are selected,
custom configuration is preserved, regenerated artifacts describe current
inputs, and any selected focused verification has an honest recorded outcome.
This guide does not itself establish the final installed 0.10-to-0.11 replay,
all-platform acceptance, or public channel availability.

## Observed state

The CI row was checked against source on 2026-10-31; the other rows keep their original observation dates and were not re-read then.

| Channel | Public today | 0.11 state | Gap |
| --- | --- | --- | --- |
| `cargo install ripr` | crates.io serves 0.10.0 | Publishes with the release | Compiles from source (needs Rust 1.95; minutes, not seconds). |
| GitHub Release server archives | 0.10.0 has all five targets plus `.sha256` | Rehearsed by `release-server-binaries.yml`; 0.11.0 assets do not exist yet | Release operator publishes from `EffortlessMetrics/ripr`. |
| `cargo binstall ripr` | Falls back to a source build (0.10.0 carries no binstall metadata) | Metadata is in source; works once 0.11.0 assets exist | Verify with a real `cargo binstall ripr` after the release. |
| CI (`ripr init --ci github`) | Compiles ripr each run | Downloads the release archive and verifies its checksum; falls back to `cargo install` when no archive exists for the runner (the `ripr-check` composite action in `.github/actions/ripr-check/action.yml`, which the generated workflow's install step runs; template in `init_workflow.rs`) | Landed in source. A repo that generated its workflow with an older ripr must regenerate it; the download only succeeds once the matching release archives exist. |
| PyPI `ripr-rs` | Only `0.11.0a1`, Linux x86-64 wheel | `release-server-binaries.yml` wraps each qualified archive payload into a platform wheel for all five targets and installs each one with pip on its native runner (#5378) | The public publisher admits one Linux x86-64 prerelease wheel per qualified source run. A stable or five-wheel release needs a reviewed publisher change and exact-candidate qualification (see [Release binaries](RELEASE_BINARIES.md)). The PyPI name is `ripr-rs`: `pip install ripr` installs an unrelated project (read back from PyPI 2026-11-21, #10732). |
| npm `@effortlessmetrics/ripr` | `0.11.0-alpha.2` on `next` (`latest` also points at the prerelease `0.11.0-alpha.1`, read back from the registry 2026-11-19), Linux x86-64 only; the launcher README says so | `release-server-binaries.yml` packs the five native packages from the qualified archive payloads plus the launcher, and installs them offline with npm on each native runner (#5378) | The [public source workflow](https://github.com/EffortlessMetrics/ripr/blob/17006048317251e29e663406ff09f02eb383cd81/.github/workflows/publish-npm.yml) stages one qualified Linux x86-64 native tarball for `next`. Publication requires separate maintainer approval. Publishing five native packages before their launcher belongs to a future multi-platform route. |
| VS Code Marketplace / Open VSX | Marketplace lists 0.10.0 (read back in a browser 2026-10-04; Open VSX not checked) | `publish-extension.yml` is source-owned | The listing's two continuation links omit `/blob/main/` and render "Not Found" (`github.com/EffortlessMetrics/ripr/docs/EDITOR_FIRST_RUN_TO_FIRST_RECEIPT.md` and `.../EDITOR_FIRST_PR_BRIDGE_WORKFLOW.md`); its description still says 0.8.x. A source docs merge does not change a published listing; the next authorized extension publication does. Installed-snippet and continuation work is owned by #4629. |
| Aqua | Local rehearsal only | [Pinned v0.10.0 Linux x86-64 GNU recipe](../packaging/aqua/README.md) | The other four archive targets await native Aqua qualification under #5557. |
| Homebrew | None | Formula draft below | Needs a tap repository and Steven's go-ahead. |

## Install time by route

Measured on one Linux container with a cold target directory (#5311). The
last two rows were re-measured on a 4-core container in October 2026 from the
same tree:

| route | seconds |
| --- | --- |
| prebuilt 0.10.0 archive (download, checksum, extract) | about 1 |
| `cargo install ripr --locked` (0.10.0 from crates.io) | 128 |
| `cargo install --locked --path crates/ripr` (0.11.0 development build, workspace profile before #6661: fat LTO, one codegen unit) | 640 |
| `cargo build --release --locked -p ripr` in the workspace (profile before #6661, 4 cores; a later run took 1037 s, and 366 s with the thin-LTO profile) | 751 |
| `cargo build --release --locked` on the packaged 0.11.0 crate (what `cargo install ripr --locked` builds, 4 cores) | 275 |

The first three rows did not record a core count and the 640 s figure ran beside
light unrelated work, so read them as rough, not an exact ratio. The 751 s and 275 s rows came from `cargo build`,
not `cargo install`, and the packaged-crate row is a local build of the output of
`cargo package`, not a download from crates.io, which carries no 0.11.0 yet.

What dominates: the `ripr` crate itself, about 700 of 907 CPU-seconds in the
workspace build (library 462 s, binary 234 s), not its dependencies (about 210
s, the largest being `rmcp`, `oxc_parser`, `ra_ap_syntax` and
`rustpython-parser` at 9 to 24 s each). The workspace `[profile.release]` sets
`lto = "thin"` and `codegen-units = 16` (it was `lto = true` and
`codegen-units = 1`, which serialized the single large crate onto one core:
1037 s against 366 s cold on 4 cores in October 2026, release binary 9% larger).
`ripr check` on this workspace took the same time with either binary (within
0.4 to 0.6 s noise, one small edit). The published crate carries no `[profile]`
section, so a crates.io install compiles with cargo's default release profile.
The release-archive producer overrides the workspace profile back to fat LTO and
one codegen unit with `CARGO_PROFILE_RELEASE_*` environment variables, so
prebuilt archives keep the fully optimized build. `cargo xtask first-run --install-published`
times the source route and the scoreboard records it as
`first_run.install_seconds`. The nightly `first-run-install.yml` workflow runs
that walk on Linux x86-64 and ARM64, macOS ARM64 and Intel, and Windows, and
ingests each platform's rows. Timing regressions compare only with a baseline
from the same runner class. `cargo xtask first-run --install-archive VERSION`
times the prebuilt route (download, checksum, extract) and walks the extracted
executable; its sample is kept apart from the source-install metric.

### Slim single-language source build (opt-in)

The default build enables Rust, TypeScript and Python (`default =
["lang-rust", "lang-typescript", "lang-python"]` in
`crates/ripr/Cargo.toml`). A source builder who only analyzes one language
can omit the other languages' parsers:

```bash
cargo build --release -p ripr --no-default-features --features lang-rust
cargo build --release -p ripr --no-default-features --features lang-rust,lang-python
cargo build --release -p ripr --no-default-features --features lang-rust,lang-typescript
```

`lang-rust` is required (the crate refuses to build without it), so every
slim recipe keeps it and adds the extra languages wanted; `lang-perl` is
available the same way (`--features lang-rust,lang-perl`). Counted as distinct crate
names in `cargo tree -p ripr -e normal` on 2026-11-14, the Rust-only graph
has 131 crates against 206 for the default graph (about 36% fewer), so the
slim build compiles and links less; the exact binary saving varies by
platform and profile and was not measured for this note. This is opt-in
only: a slim binary has no parser for the languages it omits, and the
default multi-language behavior, the workspace release profile and the
shipped release archives are unchanged.

## What blocks a developer who is not us

1. **Every fast path hangs on one event:** the 0.11.0 GitHub Release with its
   server archives. Binstall, the VS Code server download, the CI install and a
   Homebrew formula all read those assets.
2. **macOS and Windows users have no non-source path** in the package registries
   until npm and PyPI publish more than Linux x86-64. The release rehearsal now
   builds and install-tests all five targets for both registries. The release
   operator owns the channel decision. PyPI also needs the source publisher
   change described above for a stable or multi-platform release. The npm
   workflow stages one Linux x86-64 tarball for `next` and separate maintainer
   approval. A five-platform npm release needs a new publication route.
3. **First-run trust:** the archive is unsigned beyond its SHA-256. Binstall
   verifies nothing further, and Homebrew verifies the pinned hash.

## cargo-binstall

`crates/ripr/Cargo.toml` carries `[package.metadata.binstall]` pointing at
`ripr-server-v{version}-{target}.tar.gz` (`.zip` on `x86_64-pc-windows-msvc`).
The archive holds `ripr` at its root. The xtask test
`release_server::binstall_metadata` renders the templates for all five targets
and compares them with `server_asset_name`, the function the release archive
command names its assets with; a renamed asset fails the test.

Only releases built from a tree with that metadata contain it, so 0.11.0 is the
first. After 0.11.0 ships, check:

```bash
cargo binstall ripr --no-confirm   # expect a download, not a compile
ripr --version
```

## Homebrew formula (draft, not submitted)

Target: a third-party tap (`EffortlessMetrics/homebrew-tap`, which does not
exist yet), not homebrew-core. The formula installs the prebuilt archives, so
`brew install` takes seconds and needs no Rust. Fill each `sha256` from the
release's `.sha256` assets once 0.11.0 is published; do not guess them.

```ruby
class Ripr < Formula
  desc "Static mutation-exposure analyzer for Rust workspaces"
  homepage "https://github.com/EffortlessMetrics/ripr"
  version "0.11.0"
  license any_of: ["MIT", "Apache-2.0"]

  on_macos do
    on_arm do
      url "https://github.com/EffortlessMetrics/ripr/releases/download/v#{version}/ripr-server-v#{version}-aarch64-apple-darwin.tar.gz"
      sha256 "FILL_FROM_RELEASE_SHA256_ASSET"
    end
    on_intel do
      url "https://github.com/EffortlessMetrics/ripr/releases/download/v#{version}/ripr-server-v#{version}-x86_64-apple-darwin.tar.gz"
      sha256 "FILL_FROM_RELEASE_SHA256_ASSET"
    end
  end

  on_linux do
    on_arm do
      url "https://github.com/EffortlessMetrics/ripr/releases/download/v#{version}/ripr-server-v#{version}-aarch64-unknown-linux-gnu.tar.gz"
      sha256 "FILL_FROM_RELEASE_SHA256_ASSET"
    end
    on_intel do
      url "https://github.com/EffortlessMetrics/ripr/releases/download/v#{version}/ripr-server-v#{version}-x86_64-unknown-linux-gnu.tar.gz"
      sha256 "FILL_FROM_RELEASE_SHA256_ASSET"
    end
  end

  def install
    bin.install "ripr"
  end

  test do
    assert_match version.to_s, shell_output("#{bin}/ripr --version")
  end
end
```

Open points before this is real: the Linux archives are built on `ubuntu-22.04`
(glibc 2.35), and release qualification caps the required glibc symbol version at
2.34. Linux compatibility is therefore established only for glibc 2.34+ hosts;
older Homebrew Linux systems are unverified. The Windows archive has no
Homebrew analogue (Scoop or winget would be the equivalent, not drafted).

## Decisions that need the owner

- Publish 0.11.0 (unblocks binstall, the extension download, CI install).
- Create the tap repository and approve the formula.
- Decide whether npm and PyPI ship 0.11.0 on all five targets or stay
  Linux-only alphas; today's README text is honest about the alpha scope.
