# File Policy

Rust is the default implementation language for this repository.

Use Rust and `xtask` for repo automation, production logic, test harnesses,
fixture runners, release checks, and policy checks. Non-Rust programming files
are allowlisted exceptions, not casual additions.

## Approved Non-Rust Surfaces

Non-Rust files are allowed when they belong to an approved surface:

- VS Code extension TypeScript under `editors/vscode`
- stdlib Python portable native-ripr consumer under `tools/python/portable-ripr-consumer` (#4713)
- GitHub Actions workflow and issue-template YAML
- fixture inputs used by analyzer tests
- documentation and snippets
- assets
- generated or lock files with a documented owner

The canonical allowlist lives in
[non-rust-allowlist.toml](../policy/non-rust-allowlist.toml).
`cargo xtask check-file-policy` consumes this TOML directly, so each exception
records its `surface`, `classification`, `covered_by` checks, owner, and reason
in one Rust-read policy file.

### Host applicability of test coverage

`covered_by` remains required and applies on every host. Optional
`covered_by_unix`, `covered_by_windows`, `covered_by_linux`, and
`covered_by_macos` arrays supplement those common checks with `cargo test`
selectors for the named host family or OS. Unix selectors apply to Linux and
macOS as well as other Unix hosts; Linux and macOS selectors apply only to
that OS. Eligibility comes from the executing xtask host, never a selector
command's `--target` or an environment override. These scoped
arrays must be nonempty. Unknown platform fields, duplicate keys, malformed
TOML, and non-test commands in scoped arrays are rejected.

Coverage arrays use decoded TOML string values, including multiline arrays,
trailing and inter-item comments, quoted `#`, and escaped content. Entry-line
attribution comes from parsed table spans, so header-like text in strings or
comments does not create an entry. TOML value-admission checks still apply to
ignored metadata, including numeric representability; this does not add type
restrictions to the existing `expires` or `retired` fields.

The existing file-policy validator enumerates every applicable test selector
and rejects failed enumeration or zero selected tests. It reports the host,
declared applicability, selected counts, and test identities in
`target/ripr/reports/file-policy.md`. An inapplicable selector is explicitly
`not_applicable`, with `selected=not_enumerated`; it provides no coverage on
that host. Enumeration does not claim the tests executed or passed.

The Contabo Bash route uses `covered_by_linux` for its example tests,
including the contract JSON selector. The result-policy selector keeps its
existing Unix scope because it retains static tests on macOS. The required common
`covered_by = []` declares no portable test coverage. Windows and macOS
report the Linux-scoped example selectors as not applicable; Linux still rejects an empty or
failed enumeration. Simulated host controls test eligibility only and do not
establish native Windows/macOS execution or a successful scheduled lane.

For the portable native consumer, common packet-digest and source controls
remain required on Windows. The native check/pilot integration target and
Python runtime/classifier controls are Unix-only. The ledger retains the
native target under `covered_by_unix`; a native Windows consumer journey is
not implemented or claimed by this applicability declaration (#5037).

## Adding A Non-Rust Programming File

If a PR adds a non-Rust programming file, it must explain:

- why Rust or `xtask` is not the right place
- which approved surface owns the file
- whether the file is production, test, fixture, generated, config, or docs
- what CI or local check covers it

`cargo xtask check-file-policy` now applies two gates to programming-language
files such as `.ts`, `.js`, `.py`, and `.sh`:

1. the file must match the non-Rust allowlist; and
2. the file must match a Rust-coded retention rule for an approved runtime
   surface that cannot reasonably move to Rust.

Today, retained programming surfaces are:

- the sixteen literal Go source and test files in the #6373 receiver, return
  slot, same-line predicate, skip, threshold, example and subtest fixtures,
  which supply exact source spans and test identities for SPEC-0414;
- VS Code extension TypeScript under `editors/vscode`, because that client
  runs inside the VS Code Extension Host and binds directly to VS Code's
  TypeScript API;
- the stdlib Python portable native-ripr consumer under
  `tools/python/portable-ripr-consumer/` (#4713), because the consumer has
  to run in Python-capable agent environments that cannot compile RIPR or
  search PATH for it. Packet staging and oracles stay in Rust/`xtask`;
- the verbatim upstream Go files under
  `fixtures/go-judged-corpus/upstream/<subject>/input/` (#6547). Each subject
  keeps its upstream license and pins every file by digest; repository checks
  never execute them.

The seven Go admission fixtures under #6370 retain `.go` files in their `input/` directories. The package, role and build-context cases depend on literal Go source. The fixture runner and admission tests remain in Rust.

The exact `tools/activate-rust.sh` and `tools/test-activate-rust.sh` paths are also
retained for #13123. Activation must source exports into its Bash caller before
Cargo is usable. Its Bash controls inspect caller options, positional arguments
and variable attributes directly; `cargo test -p xtask --test rust_activation`
owns their Unix test integration. This exception does not retain other scripts
under `tools/`.

The explicit pre-compiler Node provisioner and its isolated controls are retained
at `tools/provision-dev.cjs` and `tools/provision-dev.test.cjs` (#13437). They
require the image's checked Node runtime, reuse existing setup authorities, and
run before Rust or npm dependencies are installed. Their process and network
surfaces remain subject to the count policies; the exception does not extend to
neighboring files.

Other repo automation, release helpers, fixture runners, and policy checks
should be converted to Rust/`xtask` rather than newly allowlisted.

The exact `tools/ci/shard-verifier-artifact.py` and
`tools/ci/test_shard_verifier_artifact.py` paths are retained for #14580. The
unprivileged verify job has no Rust toolchain and must validate the downloaded
`xtask` before executing it. Its stdlib Python controls exercise that bootstrap
and the actual workflow shell with inert ZIP payloads; the Linux Rust-owned
`shard_verifier_artifact` integration target runs them during qualification.
The exception does not retain other scripts under `tools/ci/` or make candidate
execution suitable for a privileged finalizer.

If the file does not match the current allowlist, update the allowlist with an
owner and reason in the same PR. If it is a programming-language file, also
update the Rust retention classifier in `xtask` or convert it to Rust.

## Shell Scripts

Shell scripts are denied by default.

Allowed cases are narrow:

- small workflow `run` blocks that call Cargo, `cargo xtask`, npm, or release
  actions
- documentation examples
- fixture inputs with an explicit fixture spec

Prefer:

```bash
cargo xtask release
cargo xtask ci-fast
cargo xtask check-file-policy
```

Avoid:

```text
scripts/release.sh
scripts/check.sh
scripts/generate-schema.py
```

## Workflow Shell Budget

GitHub Actions YAML is necessary, but workflow `run` blocks should remain small
or delegate to Rust/npm tooling.

Workflow `run` blocks may:

- call Cargo commands
- call `cargo xtask`
- call npm scripts under `editors/vscode`
- set simple variables
- upload or download artifacts through actions

Workflow `run` blocks should not:

- parse JSON with shell
- implement release logic inline when an `xtask` command would be clearer
- use `curl | sh`
- contain complex loops or branching without a policy exception

Known workflow budgets are tracked in
[workflow_allowlist.txt](../policy/workflow_allowlist.txt).

## Executable Bits

Checked-in executable bits are denied by default. Use `cargo xtask` instead of
checked-in scripts. Fixture exceptions must be explicit and documented.

Executable exceptions are listed in
[executable_allowlist.txt](../policy/executable_allowlist.txt). The list should
usually stay empty.

## Generated Files

Generated build output, downloaded release assets, archives, packaged VSIX
files, and local cache output should not be checked in.

Intentional generated artifacts must be allowlisted:

- Cargo and npm lockfiles
- fixture golden outputs
- future generated schema or metrics artifacts with explicit owners

Generated-file exceptions are listed in
[generated_allowlist.txt](../policy/generated_allowlist.txt).

## Dependency Surfaces

Dependency managers are approved only on explicit surfaces:

- Cargo workspace and package manifests
- the VS Code extension npm manifest and lockfile
- fixture input manifests used as analyzer inputs

New dependency manager files must be allowlisted with owner and reason. The
allowlist lives in [dependency_allowlist.txt](../policy/dependency_allowlist.txt).

## Process And Network Surfaces

Process spawning and network access belong in explicit adapter, tooling, release,
or extension surfaces.

Allowlisted process-spawn surfaces live in
[process_allowlist.txt](../policy/process_allowlist.txt). Allowlisted network
surfaces live in [network_allowlist.txt](../policy/network_allowlist.txt).

## Checks

Safe normalization:

```bash
cargo xtask shape
```

This sorts allowlist entries while preserving their headers. It does not add
exceptions or make policy decisions.

Run:

```bash
cargo xtask check-file-policy
cargo xtask check-executable-files
cargo xtask check-workflows
cargo xtask check-generated
cargo xtask check-badge-diff-policy
cargo xtask check-generated-clean
cargo xtask check-dependencies
cargo xtask check-process-policy
cargo xtask check-network-policy
```

These checks are also included in `cargo xtask ci-fast` and CI.
