# Configuration

This is the reference for every setting `ripr` reads today, including the
repository `ripr.toml` file. It pairs with:

- [Static exposure model](STATIC_EXPOSURE_MODEL.md) for what the analysis modes mean.
- [Output schema](OUTPUT_SCHEMA.md) for what each output format produces.
- [Editor extension](EDITOR_EXTENSION.md) and [Server provisioning](SERVER_PROVISIONING.md) for how the VS Code extension launches and resolves the LSP server.

## What can be configured today

`ripr` currently reads configuration from six surfaces:

1. **CLI flags** on the `ripr` binary.
2. **Repo config** in the nearest `ripr.toml` at or above the selected root.
3. **LSP `initializationOptions`** sent by an LSP client (e.g. the VS Code extension) on `initialize`.
4. **VS Code extension settings** under the `ripr.*` namespace, which the extension translates into server arguments and LSP options.
5. **Environment variables** for narrow runtime tuning of expensive local paths.
6. **Repo policy files** under `.ripr/`, including static-language allowlists,
   test intent, and suppressions.

`ripr.toml` is repository-scoped. Starting at the selected root, `ripr` walks
parent directories until it finds the nearest config, then stops at a Cargo
workspace manifest or `.git` boundary (including a dangling or cyclic `.git`
symlink). A config at the boundary still applies; a config above it does not.
A package-only `Cargo.toml` does not stop
the walk. `ripr` does not read global user config or hidden alternate config
files. `ripr.toml` is the only repository config file: a `[tool.ripr]` table in
`pyproject.toml` or a `"ripr"` key in `package.json` is not read, and
`ripr doctor` says so when it finds one and no `ripr.toml` exists. Move those
settings into `ripr.toml`. Environment variables are process-local tuning knobs and are documented
separately from repo policy.

Implicit `check` and cache root selection also respect dangling or cyclic
`.git` entries before adopting an enclosing workspace, preserving the local
project's config and explicit CLI precedence.

Configuration is for policy and tuning, not a prerequisite for first value.
`ripr.toml` has no Rust fixture/builder computed-value mapping mechanism.
Test-harness registrations identify test sources; they do not evaluate their
inputs. For an unknown input, inspect how a related test's input reaches
the changed expression and what the test actually checks. If it has an
assertion, compare what that assertion observes under the original and changed
behavior, using the project's configured test runner.

`ripr.toml` is optional, and missing config is the normal first-run state — it
uses built-in defaults. `ripr init` is **only** for teams that want to commit
those defaults to disk so they can review, version, and tune repo policy; it
does not unlock basic usefulness or enable a stronger mode. The defaults-first
adoption contract in
[RIPR-SPEC-0009](specs/RIPR-SPEC-0009-defaults-first-adoption.md) defines the
missing-config and generated-config behavior that must remain advisory.

## Cargo build temporary directories

This section is for contributors building the ripr repository itself. It does
not apply to using ripr on your own project.

For source builds of this repository, [`.cargo/config.toml`](../.cargo/config.toml)
keeps `force = true` for `TEMP`, `TMP`, and `TMPDIR` so build children that
honor those variables use the checkout's `target/` for scratch space. This
keeps linker scratch off the system temp volume when the checkout is on a
different volume.

Cargo itself starts with the values supplied by its launcher. When Cargo loads
the checkout's config, it supplies all three values as the absolute path to
`<checkout>/target` to build processes such as rustc and build scripts. The
linker inherits them from rustc, and programs launched by `cargo run` or
`cargo test` also receive them. Shell exports still reach Cargo itself, but
`force = true` replaces those values for these children. For example, the
`target/tmp/check-pr` values that `cargo xtask check-pr` passes to its nested
Cargo invocations reach those Cargo processes, whose build children receive
`<checkout>/target` again.

Cargo discovers this config when invoked from the checkout root or a
subdirectory. A `--manifest-path` pointing into the checkout from an unrelated
working directory does not load the checkout's config by itself.
[Cargo resolves `relative = true` against the parent of `.cargo/`](https://doc.rust-lang.org/cargo/reference/config.html#env).
`CARGO_TARGET_DIR` moves Cargo's build output, while these three paths still
resolve to the checkout's `target/`. Create that directory before building with
a separate output directory, especially in a fresh worktree.

On Windows, if a deep checkout makes a linker temp path too long, clone or
add a worktree in a short directory such as `ripr` directly under the root of
a drive with enough space. From that checkout root, create `target` if needed
and run Cargo there. This shortens the forced temp path while keeping scratch
under the checkout. For the missing-directory failure, see the
[workspace linker temp notes](agent-context/validation.md#workspace-linker-temp-redirect).

## Defaults-first operator profile

The built-in missing-config profile and the `ripr init` generated profile are
intended to be policy-equivalent. `ripr init` writes that policy into
`ripr.toml` so a team can review, version, and tune it; it does not enable a
stronger or more useful mode than the zero-config default. Most users do not
need to run it.

| Surface | Default policy |
| --- | --- |
| Analysis | Normal/default scans use `draft` mode and include unchanged tests as static evidence. |
| Oracles | Snapshot and mock-expectation oracles are `medium`; broad error checks are `weak`. |
| Seam diagnostics | Saved-workspace LSP seam diagnostics are on, with explicit config or initialization options allowed to disable them. |
| Report caps | Context packets and collect-context commands include up to `5` related tests by default. |
| Suppressions | SARIF, all badge formats and the repo exposure summary apply `.ripr/suppressions.toml`; human, human-full, JSON, JSON-compact, GitHub and missed-txt only mention a detected default-path file on stderr. A missing file is normal. |
| Badges | Public repo badges count unresolved canonical actionable gaps, or explicit gap-decision-ledger projection targets when a ledger is supplied. Seam-native counts remain internal inventory. Badge rendering stays advisory unless an explicit failure policy is selected. |
| Cache | The classified cache store uses an 8 MiB encoded-byte ceiling per entry or shard by default, with a secondary record cap of `20000`. Large repos can opt into higher process-local limits. |
| CI | Generated GitHub workflows upload advisory pilot/report/agent artifacts, keep SARIF rendering/upload optional, and use `continue-on-error` by default. |
| Calibration | Runtime data is imported only when explicitly supplied; `ripr` does not run mutation testing by default. |

Operator mode vocabulary maps to concrete analysis modes:

| Operator stance | Concrete mode | Scope |
| --- | --- | --- |
| Fastest feedback | `instant` | Changed Rust files only. |
| Normal/default | `draft` | Rust files in packages touched by the diff, including unchanged tests. |
| PR fast scan | `fast` | Same package-local scope as `draft` for now. |
| Deep static scan | `deep` | All Rust files in the workspace. |
| Ready preflight | `ready` | All Rust files in the workspace before separate mutation confirmation. |

Repo-scoped public signals intentionally filter out repository automation and
non-production trees so badges and repo seam reports describe the package
surface, not the toolchain around it. The production filter excludes paths under
`xtask/`, top-level fixture data, editor extension sources, `target/`,
`node_modules/`, test/example/bench trees, and `src/tests.rs`. Passing a fixture
workspace itself as `--root` still analyzes that fixture normally.

## `ripr.toml` reference

Every key `ripr.toml` accepts. An unknown key fails the load and names the
nearest valid key when one is close (``did you mean `mode`?``).
A value of the wrong type or outside the listed values fails and names the
key; most value errors also give the line and the accepted values. Check a
file with `ripr config validate`.

When `languages.enabled` is set, a section for a language it does not list
(`[languages.rust]`, `[languages.python]`, `[languages.typescript]`,
`[typescript]`, and the `producer` key of `[perl]`) has no effect. The file still loads, and `ripr config
validate`, `ripr check` and `ripr doctor` print a warning that names the
section: add the language to `languages.enabled`, or remove the section. A
binary built without that language's Cargo feature names the feature
instead of offering the list edit, because it cannot analyze the language
even when it is listed. That is the default build's answer for `[perl]
producer`.

Editors can validate and complete the file with the published JSON schema,
[`schemas/config/ripr-toml.schema.json`](../schemas/config/ripr-toml.schema.json).
For Even Better TOML or Taplo, add `#:schema` pointing at it, or map it to
`ripr.toml` in the extension's schema settings.

A test keeps this table, the schema, and the parser's accepted keys identical.

| Key | Type | Meaning |
| --- | --- | --- |
| `analysis.mode` | one of `instant`, `draft`, `fast`, `deep`, `ready` | Default analysis mode when CLI flags or LSP options do not set one. |
| `analysis.include_unchanged_tests` | boolean | Also consider tests the diff did not touch. |
| `analysis.base_ref` | string | Persistent default comparison base: a Git ref such as develop or origin/develop. An explicit --base or --diff wins; a ref that does not resolve is refused, never ignored. |
| `analysis.production_like_targets` | array of string | Repository-relative source file paths treated as production-like test infrastructure. |
| `analysis.test_harnesses[]` | array of tables | Exact custom test-harness registrations. Every field is required; `custom_harness` pairs with `libtest_mimic_v1` and `registered_attribute` with `exact_attribute_v1`. |
| `analysis.test_harnesses[].registration_id` | string |  |
| `analysis.test_harnesses[].target` | string | Repository-relative path. |
| `analysis.test_harnesses[].kind` | one of `custom_harness`, `registered_attribute` |  |
| `analysis.test_harnesses[].adapter` | one of `libtest_mimic_v1`, `exact_attribute_v1` |  |
| `analysis.test_harnesses[].marker` | string | Exact identifier path, no wildcards. |
| `oracles.snapshot_strength` | one of `strong`, `medium`, `weak`, `smoke`, `none`, `unknown` | Assumed strength of snapshot assertions. |
| `oracles.mock_expectation_strength` | one of `strong`, `medium`, `weak`, `smoke`, `none`, `unknown` | Assumed strength of mock expectations. |
| `oracles.broad_error_strength` | one of `strong`, `medium`, `weak`, `smoke`, `none`, `unknown` | Assumed strength of broad error assertions. |
| `severity.findings.exposed` | one of `info`, `warning`, `note`, `off` | Severity for `exposed` findings. `off` drops them from SARIF, GitHub annotations and editor diagnostics. |
| `severity.findings.weakly_exposed` | one of `info`, `warning`, `note` | Severity for `weakly_exposed` findings. |
| `severity.findings.reachable_unrevealed` | one of `info`, `warning`, `note` | Severity for `reachable_unrevealed` findings. |
| `severity.findings.no_static_path` | one of `info`, `warning`, `note` | Severity for `no_static_path` findings. |
| `severity.findings.infection_unknown` | one of `info`, `warning`, `note` | Severity for `infection_unknown` findings. |
| `severity.findings.propagation_unknown` | one of `info`, `warning`, `note` | Severity for `propagation_unknown` findings. |
| `severity.findings.static_unknown` | one of `info`, `warning`, `note` | Severity for `static_unknown` findings. |
| `severity.seams.strongly_gripped` | one of `info`, `warning`, `note`, `off` | Severity for `strongly_gripped` seams; `off` hides them. |
| `severity.seams.weakly_gripped` | one of `info`, `warning`, `note`, `off` | Severity for `weakly_gripped` seams; `off` hides them. |
| `severity.seams.ungripped` | one of `info`, `warning`, `note`, `off` | Severity for `ungripped` seams; `off` hides them. |
| `severity.seams.reachable_unrevealed` | one of `info`, `warning`, `note`, `off` | Severity for `reachable_unrevealed` seams; `off` hides them. |
| `severity.seams.activation_unknown` | one of `info`, `warning`, `note`, `off` | Severity for `activation_unknown` seams; `off` hides them. |
| `severity.seams.propagation_unknown` | one of `info`, `warning`, `note`, `off` | Severity for `propagation_unknown` seams; `off` hides them. |
| `severity.seams.observation_unknown` | one of `info`, `warning`, `note`, `off` | Severity for `observation_unknown` seams; `off` hides them. |
| `severity.seams.discrimination_unknown` | one of `info`, `warning`, `note`, `off` | Severity for `discrimination_unknown` seams; `off` hides them. |
| `severity.seams.opaque` | one of `info`, `warning`, `note`, `off` | Severity for `opaque` seams; `off` hides them. |
| `severity.seams.intentional` | one of `info`, `warning`, `note`, `off` | Severity for `intentional` seams; `off` hides them. |
| `severity.seams.suppressed` | one of `info`, `warning`, `note`, `off` | Severity for `suppressed` seams; `off` hides them. |
| `lsp.seam_diagnostics` | boolean | Publish saved-workspace seam diagnostics. |
| `lsp.diagnostic_profile` | one of `actionable`, `full` | Editor diagnostic profile. |
| `reports.max_related_tests` | integer, at least 1 | Default related-test cap for context packets. |
| `suppressions.path` | string | Repository-relative, slash-separated suppressions file. |
| `languages.enabled` | array of `rust`, `typescript`, `javascript`, `python`, `perl` | Enabled languages. |
| `languages.rust.generated_file_patterns` | array of string | Additive generated-source globs. |
| `languages.rust.handwritten_files` | array of string | Exact paths exempt from generated-name conventions. |
| `languages.python.handwritten_files` | array of string | Exact handwritten paths. |
| `languages.python.excluded_file_patterns` | array of string | Globs excluded from preview indexing. |
| `languages.typescript.handwritten_files` | array of string | Exact handwritten paths. |
| `languages.typescript.excluded_file_patterns` | array of string | Globs excluded from preview indexing. |
| `profiles.bun_ub.test_roots` | non-empty array of unique strings, required in `[profiles.bun_ub]` | Test-root globs. |
| `profiles.bun_ub.bridge_hints` | string, required in `[profiles.bun_ub]` | Repository-relative bridge hints file. |
| `typescript.resolve_tsconfig_paths` | boolean | Resolve tsconfig `paths` aliases. |
| `perl.producer` | one of `perl-ripr-facts`, `perllsp`, `perl-lsp` | Managed fact-packet exporter. |
| `perl.executable` | string | Exporter path; honored only when RIPR_ALLOW_REPO_PERL_EXECUTABLE=1. |
| `perl.timeout_ms` | integer, at least 1 | Per-invocation timeout. |
| `perl.cache_dir` | string | Fact cache location. |
| `overrides[]` | array of tables | Per-crate or per-path severity and oracle overrides. Each row sets exactly one of `crate` or `path`, plus a severity or oracles block. |
| `overrides[].crate` | string | Cargo package name. |
| `overrides[].path` | string | Repository-relative glob. |
| `overrides[].severity.findings.exposed` | one of `info`, `warning`, `note`, `off` | Severity for `exposed` findings. |
| `overrides[].severity.findings.weakly_exposed` | one of `info`, `warning`, `note` | Severity for `weakly_exposed` findings. |
| `overrides[].severity.findings.reachable_unrevealed` | one of `info`, `warning`, `note` | Severity for `reachable_unrevealed` findings. |
| `overrides[].severity.findings.no_static_path` | one of `info`, `warning`, `note` | Severity for `no_static_path` findings. |
| `overrides[].severity.findings.infection_unknown` | one of `info`, `warning`, `note` | Severity for `infection_unknown` findings. |
| `overrides[].severity.findings.propagation_unknown` | one of `info`, `warning`, `note` | Severity for `propagation_unknown` findings. |
| `overrides[].severity.findings.static_unknown` | one of `info`, `warning`, `note` | Severity for `static_unknown` findings. |
| `overrides[].severity.seams.strongly_gripped` | one of `info`, `warning`, `note`, `off` | Severity for `strongly_gripped` seams; `off` hides them. |
| `overrides[].severity.seams.weakly_gripped` | one of `info`, `warning`, `note`, `off` | Severity for `weakly_gripped` seams; `off` hides them. |
| `overrides[].severity.seams.ungripped` | one of `info`, `warning`, `note`, `off` | Severity for `ungripped` seams; `off` hides them. |
| `overrides[].severity.seams.reachable_unrevealed` | one of `info`, `warning`, `note`, `off` | Severity for `reachable_unrevealed` seams; `off` hides them. |
| `overrides[].severity.seams.activation_unknown` | one of `info`, `warning`, `note`, `off` | Severity for `activation_unknown` seams; `off` hides them. |
| `overrides[].severity.seams.propagation_unknown` | one of `info`, `warning`, `note`, `off` | Severity for `propagation_unknown` seams; `off` hides them. |
| `overrides[].severity.seams.observation_unknown` | one of `info`, `warning`, `note`, `off` | Severity for `observation_unknown` seams; `off` hides them. |
| `overrides[].severity.seams.discrimination_unknown` | one of `info`, `warning`, `note`, `off` | Severity for `discrimination_unknown` seams; `off` hides them. |
| `overrides[].severity.seams.opaque` | one of `info`, `warning`, `note`, `off` | Severity for `opaque` seams; `off` hides them. |
| `overrides[].severity.seams.intentional` | one of `info`, `warning`, `note`, `off` | Severity for `intentional` seams; `off` hides them. |
| `overrides[].severity.seams.suppressed` | one of `info`, `warning`, `note`, `off` | Severity for `suppressed` seams; `off` hides them. |
| `overrides[].oracles.snapshot_strength` | one of `strong`, `medium`, `weak`, `smoke`, `none`, `unknown` | Assumed strength of snapshot assertions. |
| `overrides[].oracles.mock_expectation_strength` | one of `strong`, `medium`, `weak`, `smoke`, `none`, `unknown` | Assumed strength of mock expectations. |
| `overrides[].oracles.broad_error_strength` | one of `strong`, `medium`, `weak`, `smoke`, `none`, `unknown` | Assumed strength of broad error assertions. |

## CLI flags

The CLI is the canonical, fully-supported configuration surface. All defaults
below come from [`crates/ripr/src/cli/help.rs`](../crates/ripr/src/cli/help.rs)
and [`crates/ripr/src/app.rs`](../crates/ripr/src/app.rs).

### Top-level

| Flag | Effect |
| --- | --- |
| `--help`, `-h` | Print top-level help. |
| `--version`, `-V` | Print the `ripr` version and the commit it was built from. |
| `-v`, `--verbose` | Extra diagnostics on stderr. Accepted before or after the command (not with `ripr help --json`). |

### `ripr init`

Optional. Writes a repo-local `ripr.toml` at the selected workspace root that
materializes the built-in defaults as repo policy so a team can review, commit,
and tune them. `ripr.toml` is not required — missing config uses the same
defaults. `[languages] enabled` lists the languages `ripr init` detects: `rust` first
when the repository has Rust source at any depth, then each Python or TypeScript project found. A
repository with no Rust gets only what was detected (for example
`["typescript"]`), and one where nothing is detected keeps `["rust"]`. Detection
includes TypeScript source
directly inside a child directory such as `web/`, and Python packages below the
root (for example `packages/billing/pyproject.toml` with `Cargo.toml` or
`crates/core/Cargo.toml`), the same ones a check with no config file reads. In a repository with no Rust,
`init` also lists the preview languages whose source files are present in layouts
the project markers miss (for example `mypkg/price.py` with no
`pyproject.toml`); a root with Python project markers gains nothing this way.
Hidden, `docs`/`doc`, dependency (including `fixtures`), virtualenv, cache and
build-output directories do not count, nor do generated files, `.d.ts`
declarations, Python files under `typing_tests`, or (JavaScript/TypeScript only)
tool config files and files under the root `scripts/`. `ripr doctor` uses a looser
check (a bare `package.json`, `.d.ts` files, or JavaScript also count), so it
can still suggest TypeScript after `init`; enable it by hand if that fits.
Review the list before committing. With `--ci github`, `ripr init` also writes
a non-blocking GitHub Actions workflow that builds the PR evidence packet,
writes an advisory job summary and optional review comments, uploads the
report artifacts, and optionally renders and uploads SARIF. It does not run mutation
testing, enable CI blocking policy, or unlock basic CLI usefulness.

```text
ripr init [--root PATH] [--ci github|gitlab] [--mcp] [--agents claude|codex|cursor|all] [--dry-run] [--force]
```

After writing, `init` prints `doctor` and `check` commands with the selected
root bound explicitly. Copy those commands to inspect the same repository
from another directory, including when `init` used a relative `--root`.
If its supplied spelling is not lossless, `init` tries the selected directory's
resolved filesystem path, so `--root ..` can still select a UTF-8 parent from
a directory with non-UTF-8 bytes. Symlink traversal follows the filesystem.
If neither spelling represents the selected root losslessly in a portable command,
`init` keeps its completed writes and success status, omits the follow-ups,
and names the UTF-8-parent/alias remedy. A lossless absolute UTF-8 alias to a physical root
with non-UTF-8 bytes still provides a usable command spelling.

Existing-file refusals also print complete retry commands bound to the selected
root. The config overwrite resets customizations; its dry-run preview writes
nothing, and the `--ci github --force` alternative keeps the config while
refreshing the workflow. These commands can be pasted from another directory.
If the root cannot be represented losslessly, the refusal omits executable
retries and names the UTF-8-parent/alias remedy; existing files remain intact.
Where quoting differs, a labeled PowerShell form accompanies the command.
Workflow refresh warnings from `init` and `doctor` follow the same root and
quoting rules, including the upgrade instruction emitted by an unreleased
generator. If the selected root cannot be represented losslessly, the warning
remains but its executable refresh command is omitted.

| Flag | Default | Notes |
| --- | --- | --- |
| `--root PATH` | current directory | Workspace root where `ripr.toml` should be written. |
| `--ci github\|gitlab` | _(off)_ | Also write `.github/workflows/ripr.yml`. The workflow installs `ripr` through the `ripr-check` action (`install-only`), runs `ripr reports ci-packet` for the PR evidence packet, publishes a summary comment (and inline comments when `RIPR_COMMENT_MODE=inline`), writes `ripr reports ci-summary` to the job summary, uploads the `target/ripr` and `target/ci` report artifacts, renders and uploads diff or repo SARIF while `RIPR_UPLOAD_SARIF` is true, and uses `continue-on-error` so the default path is advisory. A development build pins the last published release; if that is 0.10.0, which has no `reports ci-packet`, the workflow fails (see [CI first hour](QUICKSTART.md#ci-first-hour)). `--ci gitlab` writes `.gitlab-ci.yml` with a merge-request check and review-comments flow instead. |
| `--mcp` | _(off)_ | Also add the `ripr` MCP server to `.mcp.json` (Claude Code project config). Other servers in an existing file are kept; an existing `ripr` entry is kept unless `--force`; a symlink or a file that is not a JSON object is refused. The file is rewritten with sorted keys. Like `--ci`, `--mcp` keeps an existing `ripr.toml`. With `--agents codex`, `--mcp` also writes `.codex/config.toml`, which Codex loads in a trusted project; an existing file is only appended to, and an existing `ripr` server is kept, even with `--force`. |
| `--agents TARGET` | _(off)_ | Also add the short ripr loop (find a gap, write a test, verify, with an explicit done and stop rule) for a coding agent: `claude` writes `CLAUDE.md`, `codex` writes `AGENTS.md`, `cursor` writes `.cursor/rules/ripr.mdc`, `all` writes all three; repeatable. The text sits in a `<!-- ripr:agents:begin -->` / `<!-- ripr:agents:end -->` section appended to an existing file, so your other content is never touched; a rerun changes nothing, an edited section is kept unless `--force` refreshes it, and a symlink, a non-UTF-8 file or an unterminated marker is refused. Like `--ci` and `--mcp`, `--agents` keeps an existing `ripr.toml`; on its own (no `--ci` or `--mcp`) it does not create a missing one, so the built-in defaults stay unpinned (run plain `ripr init` for a policy file). With `cursor`, `--mcp` also merges the `ripr` server into `.cursor/mcp.json`. See [Agent quickstart](AGENT_QUICKSTART.md). |
| `--dry-run` | _(off)_ | Preview the run without writing. Prints a plan naming each target path and what would happen to it (`create`, `overwrite`, `leave existing`), then the body of each file that would be written. |
| `--force` | _(off)_ | Overwrite an existing `ripr.toml`, generated workflow, or `ripr` MCP entry. Without this flag, existing repo policy and workflow files are left unchanged. |

`--dry-run` resolves the same preconditions as the real run, so the preview
cannot disagree with the run it previews. Whenever the real run would fail, the
dry run fails with the same message and the same exit status instead of
printing a config it could not have written. The blockers are:

| Blocker | Applies when |
| --- | --- |
| `--root` is not a directory | always |
| `ripr.toml` already exists, no `--force` | only without `--ci` — see below |
| the target workflow already exists, no `--force` | with `--ci` |
| a target's parent exists but is not a directory (for example `.github` is a file) | always |

An existing `ripr.toml` is only a blocker when there is nothing else to do.
With `--ci`, the run still has a workflow to write, so an existing config is
reported as `leave existing` and the run proceeds — that is the case shown
below. Because every target is checked before anything is written, a run that
cannot finish writes nothing at all rather than half-initializing the
repository.

```text
$ ripr init --ci github --dry-run
ripr init plan (dry run — nothing was written)
  leave existing ./ripr.toml
  create         ./.github/workflows/ripr.yml

# ./.github/workflows/ripr.yml
name: RIPR
...

Rerun without --dry-run to apply.
```

A target listed as `leave existing` prints no body, because nothing about that
file would change.

### `ripr pilot`

Runs the zero-config first-run repo evidence path and writes a pilot packet.
Missing `ripr.toml` is the normal first-run state; the command uses built-in
defaults unless repo policy or explicit flags override them.

```text
ripr pilot [--root PATH] [--base REV] [--out PATH] [--mode MODE] [--max-seams N] [--timeout-ms MS]
           [--format human|json] [--quiet]
```

| Flag | Default | Notes |
| --- | --- | --- |
| `--root PATH` | current directory, then the enclosing workspace or package, or the git top level | Workspace root to analyze. `--root .` pins the current directory. |
| `--base REV` | the detected default branch | Base for the current change, as `ripr check --base` takes it. |
| `--out PATH` | `target/ripr/pilot` under the resolved root | Directory for `repo-exposure.{json,md}`, `agent-seam-packets.json`, and `pilot-summary.{json,md}`. A relative `--out` resolves against the current directory, not `--root`; pilot's printed retry and drill-in commands name the resulting absolute path. |
| `--mode MODE` | `ripr.toml` `analysis.mode`, otherwise `draft` | One of `instant`, `draft`, `fast`, `deep`, `ready`. |
| `--max-seams N` | `5` | Maximum ranked seams shown in the pilot summary. Must be positive. |
| `--timeout-ms MS` | `30000` | Maximum analysis budget in milliseconds before pilot writes a partial summary. When the default passes, the same run continues for up to 240000 more; an explicit value is a hard limit. |
| `--format FORMAT` | `human` | `human` or `json`. `json` writes the same `pilot-summary.json` document to stdout and suppresses the human terminal; packet files are still written. |
| `--quiet` | _(off)_ | Suppress analysis progress and heartbeats on stderr. Does not change the packet, exit codes, or error reporting. |

### `ripr check`

Runs the static exposure analysis and renders findings.

| Flag | Default | Notes |
| --- | --- | --- |
| `--root PATH` | current directory | Workspace root used for diff and source discovery. Without `--root`, walks up to a `Cargo.toml` containing `[workspace]`; when there is none, to the nearest `Cargo.toml`, `pnpm-workspace.yaml`, `package.json` with an array or object `workspaces` field, or `pyproject.toml` with `[tool.uv.workspace]`, else a verified git top level. Scalar `workspaces` values (string, number, Boolean, or `null`) do not mark a workspace. Arrays and objects, including Yarn object forms, are structural markers without member/glob/schema validation or package-manager execution. An unverified `.git` entry bounds the walk without selecting that directory; absent a local manifest, the current directory stays selected. A moved root and its reason are printed on stderr. When that move skips a closer `ripr.toml` from the invocation directory (`ripr doctor` and `ripr pilot` walk up and skip it the same way), stderr names the skipped directory entry and which file governed. The warning's recovery passes `--root` at the directory that holds the closer file, spelled relative to the invocation directory (`.` there, `..` or `../..` from below it), and notes that the narrower root no longer reads tests outside it (#17530). When the move climbs past a closer Python project (`pyproject.toml`, `setup.py`, `setup.cfg`) or JavaScript/TypeScript project (`pnpm-workspace.yaml`, `nx.json`, `package.json`, `tsconfig.json`) whose language the resolved root does not analyze, stderr names the outermost such directory below the root and the `--root` spelling, relative to the cwd, of the outermost project directory that would analyze that language under its own `ripr.toml` and language detection; when none would, it names the `[languages] enabled` list instead (#17531). The analyzed root does not change. |
| `--base REV` | resolved per repository | Git revision used as the diff base when `--diff` is not given. With no `--base`, ripr resolves the first of `origin/HEAD`, `origin/main`, `origin/master`, `main`, `master` that exists; when none does, it says so rather than analyzing nothing. `ripr.toml` `analysis.base_ref` replaces that search when set (see [Default base](#default-base)). An explicit `--base` is used as given and is never substituted. In a GitHub Actions pull-request job (`GITHUB_ACTIONS=true`, non-empty `GITHUB_BASE_REF`) or a GitLab merge-request pipeline (`GITLAB_CI=true`, non-empty `CI_MERGE_REQUEST_TARGET_BRANCH_NAME`, #18115), the default base is unchanged, but when it is not the branch the request merges into, stderr names that branch and the `ripr check --base origin/<branch>` to use, and an unresolved default base names `git fetch origin +refs/heads/<branch>:refs/remotes/origin/<branch>`, which also works in a `--single-branch` checkout (#17756). |
| `--diff PATH` | _(unset)_ | Path to a unified diff file. Overrides `--base`. `--diff -` reads from stdin. |
| `--candidate-tree TREE` | _(unset)_ | Analyze exactly this immutable Git tree object, deriving the diff from Git objects alone. `TREE` is a full object ID, or `HEAD`, which ripr resolves to the committed tree when the check starts and records as that tree's object ID. Mutually exclusive with `--diff` and `--base`. |
| `--candidate-base BASE` | repository's empty tree | Base treeish for `--candidate-tree` (a commit, tag, or tree OID). |
| `--path GLOB` | (all files) | Repeatable. Analyze only changed files matching the repository-relative file, directory or glob. Files left out are named in a `requested_scope_excluded` scope note on a complete outcome. |
| `--exclude GLOB` | (none) | Repeatable. Skip changed files matching the pattern; wins over `--path`. Same disclosure. |
| `--worktree` | already the default when the tree has staged or unstaged tracked edits | Diff the base against the live working tree instead of `HEAD`, including staged and unstaged tracked edits (untracked files never select it; stage them with `git add -N`). Like the committed `<base>...HEAD` diff, it starts at the merge base of the base and `HEAD`, so commits the base gained after the branch forked are not reported as branch changes (the base tip when there is no merge base, as in a shallow clone). Cannot be combined with `--diff`. |
| `--committed` | _(off)_ | Diff committed history only (`base...HEAD`) even when the working tree has uncommitted changes; the output notes that those edits were not analyzed. Cannot be combined with `--worktree`, `--diff`, `--candidate-tree`, or repo-scope formats. |
| `--legend` | _(off)_ | Print the Evidence stage, state and summary definitions in the human output (a lookup: it does not record a first run). They appear on the first standalone human run in a build tree that selects a finding (tracked by `target/ripr/legend-seen`); later runs keep one pointer line. No effect on other formats. |
| `--mode MODE` | `ripr.toml` `analysis.mode`, otherwise `draft` | One of `instant`, `draft`, `fast`, `deep`, `ready`. See the [mode reference](#analysis-modes). |
| `--format FORMAT` | `human` | See [Output formats](#output-formats) for the full set. |
| `--gap-ledger PATH` | _(unset)_ | For `repo-badge-*` formats only: render badge counts from explicit gap-decision-ledger projection targets. |
| `--json` | _(off)_ | Shortcut for `--format json`. |
| `--color WHEN` | `auto` | Style the human report: `auto`, `always` or `never`. See [Output formats](#output-formats). |
| `PATH...` | _(unset)_ | A bare path argument is the same as `--path`. |
| `--no-unchanged-tests` | `ripr.toml` `analysis.include_unchanged_tests`, otherwise tests included | Limits the source index to changed Rust files. By default unchanged tests are part of the index so `Reach` evidence can find them. |
| `--suppression-policy PATH` | _(unset)_ | Apply a suppressions TOML (same schema as `.ripr/suppressions.toml`) to the findings-based formats (human, human-full, json, json-compact, github, missed-txt, agent) and to sarif and sarif-compact. Every other format (json-terse, badge and repo formats) refuses the flag with exit 2. Relative paths resolve against `--root`; a missing or malformed policy fails the run. Without this flag, findings-based human, human-full, JSON, JSON-compact, GitHub and missed-txt formats leave the default file unapplied and disclose a detected `.ripr/suppressions.toml` on stderr; agent leaves the default file unapplied and prints no stderr disclosure. An unused malformed file stays nonfatal; stdout and exit semantics are unchanged. |
| `--write-artifact PATH` | _(unset)_ | Write a full-fidelity check artifact (`ripr-check-artifact-v2`) for later `ripr explain --from PATH` / `ripr context --from PATH` reuse. Diff-scoped findings runs only. Python truthiness findings that require a live physical audit refuse `--from`; run explain/context without it. A local, disposable derivative: never a gate, badge, or proof input. |
| `--perl-facts PATH` | _(unset)_ | Use this explicit Perl facts packet as the analysis input for Perl files. |
| `--output-dir DIR` | _(unset)_ | With a named `--diff` file, write native `badge.json`, `detail.json` and `human.txt` from one analysis plus a `manifest.json`. `DIR` must be new (its parent must exist). Does not combine with `--format`/`--json`, scope switches, `--gap-ledger`, `--write-artifact` or `--suppression-policy`. See [Output schema](OUTPUT_SCHEMA.md). |
| `--quiet` | _(off)_ | Suppress analysis progress and heartbeats on stderr. Does not change machine stdout, exit codes, or error reporting. |
| `--git-timeout SECS` | `300` | Cooperative deadline in seconds for each git invocation in the diff-load path. `0` disables it. Also settable via `RIPR_GIT_TIMEOUT`. |
| `--timeout SECS` | `600` | Wall-clock budget in seconds for the whole diff or worktree analysis (#5369). When it runs out, `ripr check` stops, exits non-zero and refuses with `analysis_timeout`: no findings are produced and the result is never a clean pass. `0` disables the budget. The budget starts when analysis starts; each git call before that is bounded by `--git-timeout`. After a finished analysis, looking up the repair and test-stub starts for the selected finding spends only what is left of the same budget (#15996): when that runs out the findings are kept, the exit code is unchanged, no start is printed, and where the finding would otherwise name a repair start the screen says the lookup ran out of the budget (a finding that never names one stays without that line). Also settable via `RIPR_CHECK_TIMEOUT`. |

Cancelling a `ripr check` run (for example with Ctrl-C) is clean for the files ripr writes itself: outputs and cache entries are written atomically, so an interrupted run leaves no partial report file and no corrupt cache, and the next run simply recomputes and recovers. A file the shell redirects stdout into (for example `ripr check --format repo-exposure-json > report.json`) is owned by the shell, not ripr: an interruption can truncate it, and re-running rewrites it.

### Environment Variables

Environment variables are process-local tuning knobs. They do not change
repo-policy defaults in `ripr.toml`, and they should be set only for the command
that needs the tuning.

| Variable | Default | Effect |
| --- | --- | --- |
| `RIPR_CACHE_DIR` | (none) | Relocate the entire cache base directory (the cache is disposable; see below). When set to a non-empty path, all cache reads and writes use that path instead of `{workspace_root}/target/ripr/cache`. Useful for read-only or immutable source checkouts and for redirecting the cache to a faster or larger volume. When unset or empty, default behaviour is unchanged, except that `ripr check` refuses to run when `target`, `target/ripr`, `target/ripr/cache` or `target/ripr/reports` under the workspace is a symlink resolving outside it (a checked-in link could otherwise redirect where ripr writes); set `RIPR_CACHE_DIR` to choose the location explicitly (#7781). The variable moves only the cache: it does not waive `ripr pilot`'s check of a report directory under `target/ripr`, so pass an `--out` outside `target/` as well (#9365). `ripr doctor` reports whether `RIPR_CACHE_DIR` is active and shows the resolved location and total size. |
| `RIPR_MAX_DIFF_CHANGED_LINES` | `100000` | Maximum added plus removed diff lines recorded while parsing a unified diff before `ripr check` fails closed with `diff_scope_oversized`. It counts the files ripr analyzes, in every language; all other files, such as JSON or lockfiles, together may carry 10 times as much, so a regenerated data file does not refuse the source change beside it. This is a streaming guard: context, quarantined conflict lines, and scope-dropped sections do not count. Per-language adapter limits (`RIPR_MAX_DIFF_CHANGED_RUST_LINES`, Python, TypeScript) may still refuse earlier or with a tighter bound. With `--json`, the command still exits non-zero but emits a limited artifact with `analysis_scope.run_status = "diff_scope_oversized"` and `downstream_consumable = false`. Raise only for a single command on a machine with enough memory, or split the extraction PR. Must be a positive integer. Invalid values fail with a diagnostic naming the variable. |
| `RIPR_MAX_DIFF_CHANGED_RUST_LINES` | `2000` | Maximum added plus removed Rust diff lines that `ripr check` will expand into probes. Applied to the files the run actually analyzes: a larger diff degrades into a bounded `limited_partial_scope` partition (`RIPR_PARTIAL_DIFF_LINE_BUDGET`, clamped to the smallest limit among the enabled languages the diff contains) instead of refusing (#13641). A file that alone exceeds its own language's limit is never split or analyzed: it is left out of the partition, listed in `analysis_scope.over_limit_files`, counted as uninspected and disclosed with the limit it exceeds, and the files that fit are still analyzed (stop reason `file_exceeds_analysis_limit` when nothing else stopped selection). It fails closed with `diff_scope_oversized` only when no changed file fits its language's limit. The variable is read only when the Rust (or Perl) adapter is enabled. With `--json`, that refusal still exits non-zero but emits a limited artifact with `analysis_scope.run_status = "diff_scope_oversized"` and `downstream_consumable = false`. This protects constrained runners from large code-motion diffs that touch few files but produce thousands of probes. Raise only for a single command on a machine with enough memory, or split the extraction PR. Must be a positive integer. Invalid values fail with a diagnostic naming the variable. |
| `RIPR_MAX_DIFF_CHANGED_PYTHON_LINES` | `2000` | Maximum added plus removed Python diff lines that `ripr check` will hand to the Python adapter. Measured over the files the run analyzes, before any preview adapter runs and only when the Python adapter is enabled: a larger diff (for example a 167-file django extraction) degrades into a bounded `limited_partial_scope` partition instead of burning minutes or the whole timeout (#13641), a file over the limit on its own is left out of the partition, and only a diff in which no file fits still fails closed with `diff_scope_oversized`. With `--json`, the command still exits non-zero but emits a limited artifact. Must be a positive integer. Invalid values fail with a diagnostic naming the variable. |
| `RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES` | `2000` | Maximum added plus removed TypeScript diff lines that `ripr check` will hand to the TypeScript adapter. Like the Python limit it is measured over the files the run analyzes: a larger diff degrades into `limited_partial_scope`, a file over it on its own is left out, and only a diff in which no file fits fails closed with `diff_scope_oversized` (#13641). Counts the whole routed TS/JS source family the one adapter reads (`.ts`/`.tsx`/`.mts`/`.cts` and `.js`/`.jsx`/`.mjs`/`.cjs`), and is checked when either the `typescript` or `javascript` language is enabled, before any preview adapter runs. Same repair route as the Rust limit: narrow the diff with `--path`/`--exclude` or raise the limit for a single command. Must be a positive integer. Invalid values fail with a diagnostic naming the variable. |
| `RIPR_MAX_DIFF_INDEX_FILES` | `10000` | Maximum Rust files that diff-scoped analysis will load into the Rust index before failing closed with `diff_scope_oversized`. This is a memory guard: measured runs cost about 0.1 to 0.35 MB per indexed file, so the default stays within a 7 GB runner. Speed is bounded separately by `RIPR_DIFF_NARROW_INDEX_FILES`; a selection that stays above that threshold after narrowing (for example a changed package that alone holds more files) still runs up to this limit. With `--json`, the command still exits non-zero but emits a limited artifact with `analysis_scope.run_status = "diff_scope_oversized"` and `downstream_consumable = false`. Lower it on a constrained runner; raise it only for a single command on a machine with enough memory, or reduce the diff scope. Must be a positive integer. Invalid values fail with a diagnostic naming the variable. The same value bounds the number of changed files a parsed diff may name. |
| `RIPR_DIFF_NARROW_INDEX_FILES` | `1200` | Index size above which a Draft/Fast selection narrows the packages that depend on the changed ones under `RIPR_DIFF_DEPENDENT_SCOPE=auto`, and at which the on-demand reach widening stops and names `rust_transitive_reach_unresolved` instead. It bounds time, not memory, and never refuses a run. Values above the effective `RIPR_MAX_DIFF_INDEX_FILES` are clamped to it, so lowering the hard limit keeps narrowing at or below it. Must be a positive integer. Invalid values fail with a diagnostic naming the variable. |
| `RIPR_DIFF_DEPENDENT_SCOPE` | `auto` | How Draft/Fast diff analysis indexes packages that depend on the changed ones (#5320). `auto` indexes them whole while that fits under `RIPR_DIFF_NARROW_INDEX_FILES` and switches to `named` when it would not. `named` keeps the changed packages whole and admits a dependent file only when it can change a result: it names a changed owner the changed packages leave undecided, declares a same-named function, type or trait impl, sits in a package nested under a changed one, is a registered harness target, composes modules with `include!` or `#[path]`, or runs a Cargo binary when a binary changed. The bounded transitive and macro reach witnesses widen on demand to the owner's caller levels; when that widening would exceed `RIPR_DIFF_NARROW_INDEX_FILES` and the narrowed index names no witness itself, the finding names `rust_transitive_reach_unresolved` with the file count instead of refusing the whole run. `named` can be slower than `full` when the witness widening admits most dependent files. `full` always indexes the whole reverse dependency closure, which `RIPR_MAX_DIFF_INDEX_FILES` then bounds. Any other value fails every diff run, in any mode, with a diagnostic naming the variable. |
| `RIPR_PARTIAL_DIFF_FILE_BUDGET` | `200` | Changed-line files a diff-scoped analysis inspects before returning a bounded `limited_partial_scope` result (RIPR-PROP-0019): the run analyzes a deterministic whole-file partition (supported-language files first, then package path, then file path) and discloses the exact selected paths, lower-bound uninspected counts, a named stop reason, and `gate_eligibility = "ineligible"` under `analysis_scope` in the JSON output. The human output names the budget that stopped the run with its effective size (for example `the file budget of 200 changed file(s) (RIPR_PARTIAL_DIFF_FILE_BUDGET=200)`), the number of findings produced before the stop, the lower-bound uninspected scope (or, when every changed file ripr's language adapters read was selected, that the result still stays partial), and the smallest budget values that admit the next file, stopping budget first, each followed by the value that selects the whole diff when that value fits the effective analysis-cost limits and the whole diff's changed packages fit `RIPR_MAX_DIFF_INDEX_FILES` (the index guard still applies to dependent packages the wider run adds; for example `raise RIPR_PARTIAL_DIFF_FILE_BUDGET to at least 201 (240 to select the whole diff) and RIPR_PARTIAL_DIFF_LINE_BUDGET to at least 1040 (1300 to select the whole diff), then re-run`)); a value only just above the current budget can select the same partition again, and the next-file minimum alone can leave the run partial. The JSON `analysis_scope.continuation` string, the LSP top limitation (`ripr: Show Main Analysis Limit` in VS Code) and the `diff_scope_oversized` analysis-outcome recovery carry the same instruction. A partial result is advisory only — never a gate, baseline, badge, or RIPR Zero input — and raising this variable is the only continuation route. Values above the effective `RIPR_MAX_DIFF_INDEX_FILES` limit (its env override when set, otherwise the `10000` default) are clamped to that effective limit with a disclosure. Must be a positive integer; invalid values fail closed as `partial_budget_invalid`. |
| `RIPR_PARTIAL_DIFF_LINE_BUDGET` | `1000` | Added plus removed changed lines a diff-scoped analysis inspects before returning `limited_partial_scope`. A later whole file that would exceed the remaining budget is excluded (never an overshoot); the first selected file is always analyzed even when it alone exceeds the budget (stop reason `line_budget_exceeded_on_first_file`), unless it also exceeds its own language's changed-line limit (`RIPR_MAX_DIFF_CHANGED_RUST_LINES`, `RIPR_MAX_DIFF_CHANGED_PYTHON_LINES` or `RIPR_MAX_DIFF_CHANGED_TYPESCRIPT_LINES`; Perl uses the Rust limit), in which case it is left out and the next file that fits is selected instead (#13641). Values above the smallest effective changed-line limit among the enabled languages the diff contains (each its env override when set, otherwise the `2000` default; only those languages' limits clamp the line budget, so lowering the Python limit never shrinks the budget of a Rust-only diff) are clamped to that limit with a disclosure — so a runner that raises the max limit accepts a line budget up to the same ceiling instead of silently truncating it back to the default. A widen instruction that asks for a line budget above that limit also names each such language limit below it (for example `RIPR_MAX_DIFF_CHANGED_PYTHON_LINES to at least 700 (it caps the line budget, currently 500)`), so following it widens the partition instead of being clamped back to it. Preview files the Python or TypeScript/JavaScript adapter refuses as generated or excluded are never partition candidates, just as generated Rust is not: they neither consume the budget nor appear in `over_limit_files`. Must be a positive integer; invalid values fail closed as `partial_budget_invalid`. |
| `RIPR_REPO_SEAM_CACHE_LIMIT` | `20000` | Secondary maximum classified seam *count* per single entry or shard in the full repo seam cache. Encoded bytes are the primary bound (`RIPR_CLASSIFIED_SEAM_CACHE_SHARD_BYTES`). Raise this to allow more records per shard only when those records still fit the byte ceiling and the machine has enough disk and time budget. Must be a positive integer. Invalid values fail with a diagnostic naming the variable. |
| `RIPR_CLASSIFIED_SEAM_CACHE_SHARD_BYTES` | `8388608` (8 MiB) | Encoded-byte ceiling for a classified-cache entry, shard, or manifest on read, and for an entry or shard on write (RIPR-SPEC-0222). The reader also limits reconstructed related-test references per entry or shard to the ceiling divided by the larger of 8 and the size of one `Arc` slot (1,048,576 at the default on 64-bit hosts); an over-limit unit is ignored and recomputed. This slot bound excludes the encoded buffer, decoded index vectors, and final multi-shard payload, and is not a process RSS guarantee. Record-count env vars are secondary write limits. A single record that cannot fit is skipped with `skipped_oversized_record_index_*` (`skipped_oversized_metadata_ceiling_*` when the metadata overflows); analysis output stays usable and one stderr line names the record, its encoded size and the value that fits. Must be a positive integer for writes; an invalid read value falls back to the default ceiling. |
| `RIPR_MODULE_TREE_SCAN_CACHE_BYTES` | `33554432` (32 MiB) | Load ceiling for the single module-tree scan bundle (`scans.json`). A bundle above the ceiling is never allocated whole; the load degrades to a cold rebuild, so analysis output stays correct and only the warm-run benefit is lost. Raise this only for workspaces whose legitimate bundle exceeds 32 MiB. Must be a positive integer; an invalid value falls back to the default ceiling rather than failing the load. This is a load-path bound, not a process RSS guarantee. |
| `RIPR_QUIET` | unset | Silences the stderr `ripr progress:` stream exactly like `--quiet` for `ripr check`, `explain`, `context`, `pilot`, `doctor`, `evidence-health` and the seam inventory of a `ripr repair` start (#11580, #15616), for every step `ripr reports ci-packet` runs, for the analyses `ripr first-pr --run-chain` (or `start-here --run-chain`) runs, and the progress narration and `wrote <path>` lines of `ripr repair`, `ripr continue` and `ripr agent repair` (#11598). Unset, empty, `0` and `false` (any case) keep progress; any other value silences it. Stdout, exit codes, result lines and refusal/error prose are unchanged. Intended for agent harnesses that merge stderr into the model's view. |
| `RIPR_COLOR` | `auto` | Styling choice for human output (ADR 0029): `auto` styles only when stdout is a terminal, `always` styles even when redirected, `never` never styles. Unknown values read as `auto`. `ripr check --color` wins over it; `ripr doctor` reads only the variable. `NO_COLOR` (any value) turns styling off under every choice. Machine formats are never styled. |
| `RIPR_VERBOSE` | unset | Turns on the stderr diagnostics of the global `-v`/`--verbose` flag for every command, for harnesses that cannot edit argv (editor server, MCP host, Git hook, CI): analyzed languages, mode and diff scope, per-phase timings (`ripr: timing [worktree] analyzing took 412 ms`), and one `ripr: verdict` line per reported finding (at most 50) naming its class, stage states and the first stage that is not `yes` with its recorded reason. Unset, empty, `0` and `false` (any case) leave it off; any other value turns it on. It prints no notice of its own and is ignored on `ripr help --json` and on any `--version` query. Unlike the `-v` flag, which also widens `ripr doctor`, `ripr agent card`, `ripr agent status` and the file-cache fields of `ripr check --format json` and writes the `ripr pilot` timings file, the variable never changes stdout, JSON or exit codes. See [Troubleshooting](TROUBLESHOOTING.md#attach-a-verbose-log) for attaching the log to a bug report. |
| `RIPR_PROGRESS` | unset | Keeps the stderr `ripr progress:` stream when a machine format (`--json`, `--format json`, `sarif`, `badge-*`, `agent` and the other document formats; `ripr context`; `ripr pilot --format json`; `ripr repair --json`) is selected and stderr is not a terminal, where progress is off by default (#11598). Unset, empty, `0` and `false` leave that default; any other value restores the stream. `--quiet` and `RIPR_QUIET` win over it. A terminal keeps progress, redrawn in place; with `TERM=dumb` or under CI (`CI` or `TF_BUILD` set to anything but empty, `0` or `false`) a terminal is treated like a pipe, so a CI pseudo-terminal gets plain lines instead of one line of repeated redraws. A human format on a non-terminal stderr holds it for the first 2s (a run that finishes sooner prints nothing); `RIPR_PROGRESS=1` makes those lines immediate. |
| `RIPR_GIT_TIMEOUT` | `300` | Cooperative deadline in seconds for each git invocation in the diff-load path. A git command that exceeds the deadline is terminated and the error names `git_invocation_timeout`. ripr also tries to end the processes that command started (the real Git behind a `git` wrapper script, for example); on Unix that pass is best effort. `0` disables the deadline. Must be a non-negative integer; an invalid value fails closed (exit `2`) with an error naming the variable. An explicit `ripr check --git-timeout SECS` overrides the environment value. `ripr mcp` refreshes read it from the server's environment with the same default and parser; there an invalid value fails the refresh with `config_invalid`. |
| `RIPR_CHECK_TIMEOUT` | `600` | Wall-clock budget in seconds for one `ripr check` diff or worktree analysis (#5369). Past the budget the run is stopped and refuses with `analysis_timeout` (exit non-zero, no findings, never a clean pass). `0` disables the budget. Must be a non-negative integer; an invalid value fails closed with an error naming the variable. An explicit `ripr check --timeout SECS` overrides the environment value. |
| `RIPR_ALLOW_REPO_PERL_EXECUTABLE` | unset | Only the exact value `1` lets `[perl].executable` from `ripr.toml` run as the Perl facts exporter. Otherwise ripr ignores the key, says so, and runs the exporter from `PATH`, so a cloned repository cannot choose a program for ripr to run. |
| `RIPR_MAX_REPO_INDEX_FILES` | `1200` | Maximum Rust files a repo-scoped analysis will load into the index before failing closed as `repo_scope_oversized`. The analysis is not run when the limit is exceeded, so the result is never a silently partial one. Scope the run with `ripr check --diff` or raise the limit. Must be a positive integer. |
| `RIPR_REVIEW_GUIDANCE_MAX_INDEX_FILES` | `5000` | Maximum unique files admitted by one `ripr review-comments` guidance dispatch: the analyzable workspace corpus plus present changed owner-attribution inputs, including generated/excluded changed files that attribution reads. Counted before either owner indexing or corpus materialization. It was `1200` while the guidance second stage evaluated every caller-file seam (the #3768 and #12940 memory failures). With that stage bounded, a 2,646-file workspace peaked under 2 GB for diffs of 3 to 238 files, so the default admits about twice that (#12940). It does not follow the `10000` diff memory guard, because guidance indexes the whole workspace. Over-limit dispatches fail as `review_guidance_oversized`; the run receipt stays `failed`, names the limitation and repair route, and no guidance artifacts are published. The xtask wrapper preserves the classification so consumers can distinguish incomplete instrumentation from a real gap. No silent truncation. Raise only on a measured, sufficiently resourced runner, or reduce workspace inputs; narrowing only the diff does not reduce the workspace file count. This is an input limit, not an RSS bound or a guarantee that admitted guidance completes. Positive integer required; invalid values fail closed, while `--help`/`-h` remain available. |
| `RIPR_REVIEW_GUIDANCE_MAX_PAYLOAD_BYTES` | `268435456` (256 MiB) | Sum of changed diff bytes and the metadata source-byte total for the same unique input set. The shared generated-source classifier also inspects bounded headers/vendor markers, respecting handwritten-file declarations and stronger exclusions. The few-giant-files admission axis; a source-byte count is not the expanded index's memory usage. The same named failure and receipt contract applies before owner indexing or workspace loading. For `ripr review-comments`, Git range diff stdout is also captured under this byte ceiling while the child runs (#5000), so an oversized diff is refused before unbounded ingress allocation. Raise only after runner measurement, or reduce corpus and/or diff bytes. Positive integer required; invalid values fail closed except for help. |
| `RIPR_REPO_EXPOSURE_SEAM_LIMIT` | `10000` | Maximum seams a full-repo `repo-exposure` analysis classifies before capping. When the cap fires, the run reports `run_status = "seam_limit_applied"` with a `limitations[]` entry naming the analyzed and total seam counts, this variable, and a repair route. Set to `0` to analyze all seams; any other value that is not a positive integer exits `2` and names the variable. `ripr doctor -v` reports this cap under its known limitations. `ripr pilot` scopes this built-in default to its seam budget (`RIPR_PILOT_SEAM_BUDGET`, 2000) while the variable is unset, so it does not classify seams it would not rank; the cut is disclosed as the pilot budget. An explicit value, including `0`, applies as set. |
| `RIPR_PILOT_PACKET_BUDGET` | `3` | Maximum packets written to the `ripr pilot` `agent-seam-packets.json` artifact (#11951). A repo-scope run can hold hundreds of packets (2-4 MB), nearly all `inspect_static_limitation`, which is more than an agent can read. The file keeps `write_targeted_test` packets first, then static-limitation packets, each in its existing order and byte-identical to the uncut packet. When the bound cuts, the file reports `run_status = "packet_bound_applied"` (unless a seam cap or declined files already own it) and a `limitations[]` entry `pilot_packet_bound_applied` with `packets_emitted` and `packets_eligible`, plus `actionable_packets_omitted` and a message when the cut drops `write_targeted_test` packets themselves (#12064). Set to `0` to write every packet; any other value that is not a positive integer exits `2` and names the variable. `ripr check --format agent-seam-packets-json` and the `next` block are unaffected. |
| `RIPR_PILOT_REPO_EXPOSURE_BYTES` | `8000000` | Byte budget for the `seams[]` entries of the `ripr pilot` `repo-exposure.json` (#12108). `RIPR_PILOT_SEAM_BUDGET` bounds the seam count only: at the default 2000 seams the file measured 13.1 MB on this repository (about 6.6 KB per seam, mostly each seam's `evidence_record`). When the entries exceed the budget, the file keeps the current-change seams first, then the remaining seams in pilot ranking order, then the rest in inventory order (written in inventory order); a seam that does not fit is skipped (counted in `seams_skipped_over_budget` when a later seam of its group was kept), and a group that skipped a seam ends the selection. It sets `run_status = "limited_repo_exposure_bytes"` (a seam limit keeps `seam_limit_applied`), adds a `limitations[]` entry `pilot_repo_exposure_byte_bound_applied` with `seams_rendered`, `seams_total`, `seam_bytes_rendered`, `byte_budget`, `limit_source`, `control` and `repair_route`, drops the `artifact` identity, and `pilot-summary.json` carries `repo_exposure_byte_bound`. A bounded file is not a comparable snapshot: `ripr outcome` and `ripr agent verify` refuse it by name. `agent-seam-packets.json`, `repo-exposure.md` and the ranking still cover every seam. Set to `0` to write every seam; any other value that is not a positive integer exits `2` and names the variable. Agents should read `pilot-summary.json` and `agent-seam-packets.json` first, and treat `repo-exposure.json` as the bounded seam listing. The budget counts each kept entry's bytes plus the 2-byte `,\n` separator the writer adds between entries, so the written `seams[]` content never exceeds it; the document adds a few KB of metadata and array framing. Sizing renders every seam once before the cut (the same per-seam serialization the writer performs), so the control bounds output bytes, not analysis time. Because a bounded file is not a comparable baseline, `ripr pilot` then prints `before_snapshot_command` (`ripr check --format repo-exposure-json` to `before.repo-exposure.json`) and points `outcome_command` at that file; `ripr calibrate cargo-mutants` also refuses a bounded file. |
| `RIPR_PILOT_MAX_COLD_FILES` | unset | Positive limit on selected Rust files for a pilot inventory that has no usable classified cache entry. Exact cache hits remain eligible at any size. An oversized miss reports both counts and refuses before building the index. Unset to attempt the full inventory. |
| `RIPR_PILOT_SEAM_BUDGET` | `2000` | Maximum seams written to `ripr pilot` artifacts (`repo-exposure.json`, `agent-seam-packets.json`). Set to `0` to disable the budget and write all seams, which may produce very large files; any other value that is not a positive integer exits `2` and names the variable. When the budget applies, both artifacts carry a `limitations[]` disclosure naming the variable and a repair route. The budget bounds seam count, not bytes: measured on this repository (181,217 seams, budget 2000) `repo-exposure.json` is 13.1 MB (about 6.6 KB per seam on disk, dominated by each seam's `evidence_record`), so size scales roughly as 6.6 KB times the budget (#11951). It is the `ripr outcome --before/--after` snapshot, not a file to read end to end; an agent should follow `next.inspect_packet` to `agent-seam-packets.json` (bounded by `RIPR_PILOT_PACKET_BUDGET`) or `pilot-summary.json`. `RIPR_PILOT_REPO_EXPOSURE_BYTES` now bounds the bytes of `repo-exposure.json` `seams[]` (#12108); a byte-bounded file is no longer a comparable `ripr outcome` snapshot. A file cut by this budget (or by `RIPR_REPO_EXPOSURE_SEAM_LIMIT`) keeps a prefix of the inventory, so `ripr outcome`, `ripr agent verify` and `ripr calibrate cargo-mutants` refuse it by name and control (#12150); `ripr pilot` then points `outcome_command` at a full `before.repo-exposure.json` baseline. |
| `RIPR_CHECK_FINDINGS_BYTES` | `1000000` | Byte budget for the findings array in `ripr check --format json`. When it engages, the document carries a `limited_findings_bound` run limitation naming the variable and `analysis_outcome.document_complete: false` with rendered/total counts. The budget keeps the highest-priority findings (candidate-current, then the strongest gap classes) and the limitation names the dropped counts per class and file. Set to `0` to remove the cap; an unparseable value fails the run. |
| `RIPR_SARIF_RESULTS_BYTES` | `1000000` | Byte budget for the results array in `ripr check --format sarif` and `--format repo-sarif`. When it engages, the run properties carry `results_rendered`, `results_total`, `results_omitted`, `results_byte_budget`, `limited_results_bound: true` and `document_complete: false`, the run carries a warning `toolExecutionNotifications` entry, `ripr check` warns on stderr (the generated workflow's log and job summary state the count), and a `run_status` that would read `complete` reads `incomplete` (`sarif`) or `limited_results_bound` (`repo-sarif`); results are kept by level (errors, then warnings, then notes) and rendered in their original order; the first admitted result always renders. Set to `0` to remove the cap; an unparseable value fails the run. |
| `RIPR_PYTHON_MAX_WORKSPACE_FILES` | `4000` | Maximum `.py` files discovered in one diff-mode Python walk; exceeding it produces a named limitation, and changed `.py` files are kept past it (the byte budgets still apply). Sized so a Django-sized workspace (about 2,900 files) completes in diff mode; separate from the repo-mode `RIPR_MAX_REPO_INDEX_FILES` working set. Invalid or zero values use the default bound. |
| `RIPR_PYTHON_MAX_FILE_READ_BYTES` | `16777216` (16 MiB) | Maximum bytes accepted from one Python source file; an oversized file is refused with a named limitation. Invalid or zero values use the default bound. |
| `RIPR_PYTHON_MAX_WORKSPACE_READ_BYTES` | `67108864` (64 MiB) | Aggregate Python source-read budget per analysis run. When it cannot cover the workspace, a diff reads the changed files first, then tests named after them, then each `conftest.py` above those files, then the files closest to them (#21307). Invalid or zero values use the default bound. |
| `RIPR_TS_MAX_WORKSPACE_FILES` | `20000` | Maximum candidate TypeScript/JavaScript source files (routed extensions minus the generated-name family) counted during workspace discovery. Directories, assets and generated files do not consume it, but a total-entry backstop of 5 times this value (100,000 by default) still stops a walk over a huge non-source tree. A diff visits directories on changed source paths first, then the immediate child directories of the containing directories below the workspace root. Each directory’s files are processed in sorted-name order. Exceeding either bound stops discovery and discloses a truncated workspace; it does not establish a complete analysis. Invalid or zero values use the default bound. |
| `RIPR_TS_MAX_FILE_READ_BYTES` | `16777216` (16 MiB) | Maximum bytes accepted from one TypeScript/JavaScript source file. An oversized file produces the named `file_read_capped` limitation. The per-run disclosure of refused files is bounded to a stable-sorted sample of 8 paths plus one summary entry carrying the true refused count (#5022); every oversized file is still refused. Invalid or zero values use the default bound. |
| `RIPR_TS_MAX_WORKSPACE_READ_BYTES` | `67108864` (64 MiB) | Aggregate TypeScript/JavaScript source-read budget per analysis run. When it cannot cover the workspace, a diff reads the changed files first, then tests named after them, then the files closest to them (#21307). Exhaustion produces the named `workspace_read_budget_exhausted` limitation, folded into the same bounded sampled disclosure as `file_read_capped`. Invalid or zero values use the default bound. |
| `RIPR_NO_IMPACT_FAST_PATH` | eligible when unset | Set exactly `0` to disable the warm no-impact fast path and force the conservative scoped path. Other values leave the fast path eligible; eligibility still depends on current input and cache identity. |
| `RIPR_REPO_EXPOSURE_LATENCY_TRACE` | off when unset | When present, emits diagnostic phase/cache trace lines for repo-exposure analysis, plus one end-of-run `ripr_resource_cost_receipt` line carrying the process's own CPU time and peak resident memory, one `ripr_private_memory` line with the memory it owns when it ends (Linux only; without the program file's pages), and one `ripr_cache_family_store_receipt` line naming classified-seam and corpus-fingerprint store failures (an empty row list when healthy), and one `ripr_work_counts` line with this process's real parse counts per language and the seams handed to evidence passes and to the compact classification path, `evidence_seams_evaluated` and `compact_evidence_seams_evaluated` (#17484, #18584). Presence enables tracing even if the value is empty or `0`; it does not change the analysis verdict. Everything goes to stderr, so stdout JSON is unchanged. Linux and Windows observe both figures; any other host, or a failed source read, names an explicit unavailable state and reports no number. |
| `RIPR_REPO_EXPOSURE_LATENCY_RECEIPT_TOKEN` | unset | Only read with `RIPR_REPO_EXPOSURE_LATENCY_TRACE`. A harness that scrapes the stderr receipts sets a fresh per-xtask-process (not per-run) 1-64 character ASCII alphanumeric value; the `ripr_file_fact_cache_receipt`, `ripr_cache_family_store_receipt`, `ripr_resource_cost_receipt`, `ripr_private_memory` and `ripr_work_counts` lines then read `<prefix> token=<value> <json>` and the phase lines read `ripr_repo_exposure_latency token=<value> phase=...`, so a line that only starts with the prefix is not trusted. It is an anti-forgery marker for text echoed from the analyzed repository, not a secret from the analyzer process itself. Unset or invalid, the lines keep the plain `<prefix> <json>` shape. It authenticates a line's origin for the harness; it changes no analysis verdict. |
| `RIPR_PERSIST_LATENCY_TRACE` | off when unset | When present, emits diagnostic `ripr_persist_latency` wall-clock lines for repair-attempt persist spans: baseline capture (git inventory, worktree identity, index records, stability recheck, serialize, write), per-artifact staging (read, write, digest), the persist total, and after-phase state recapture (`reevaluate_*`). Presence enables tracing even if the value is empty or `0`; it does not change any verdict. Everything goes to stderr, so stdout JSON is unchanged. |
| `RIPR_GENERATED_AT` | unset (current time) | Pins `artifact.generated_at` in `check-findings-json`, `repo-exposure-json`, `repo-seams-json` and the `ripr pilot` `repo-exposure.json` to the given stamp, so two runs over the same inputs by the same build write the same bytes, `artifact.content_sha256` included (#14230). The value must be exactly `unix_ms:<milliseconds since the Unix epoch>` (for example `unix_ms:1778179200000`); any other non-empty value refuses the run instead of stamping the current time. Unset or empty stamps the current time. Set it only for the command that needs reproducible bytes: readers that age an artifact from its stamp see the pinned time, not the time of the run. The same pin also sets `written_at` in a `ripr receipt write` receipt (truncated to whole seconds; a stamp past year 9999 is refused) and `generated_at` in the legacy `ripr agent receipt`, `ripr first-action` and `ripr assistant-loop` documents, a baseline's `created_at`, and the PR review front panel, comment publish plan, policy readiness, report packet index, gap decision ledger and TypeScript limitation reports, so each of those repeats byte for byte too. The pin sets the stamp only; it never moves a deadline judgment. `ripr zero status` judges review deadlines against its own stamp, so it stays on the current time, and `ripr policy suppression-health` still compares expiry dates with today's date, so its findings can change across a deadline under one pin. It does not affect the badge `generated_at` or a `ripr feedback` record. |
| `RIPR_REVIEW_EVIDENCE_WINDOW_SIZE` | `32` | Seams per evaluation window in the diff-scoped Rust evidence stream that `ripr review-comments` and `ripr agent brief` read. A workload-diagnosis knob: it changes how many seams are held at once, not the classifier, ranking or omission policy. Must be a whole number from 1 to 256; any other value fails the run with an error naming the variable. |
| `RIPR_FIRST_PR_RUN_CHAIN_STEP_TIMEOUT_SECS` | `7200` | Wall-clock bound in whole seconds for each step of `ripr first-pr --run-chain`. `0` removes the bound. A value that is not a whole number is refused rather than read as unbounded. |
| `RIPR_TOOLCHAIN` | unset | Cache identity only. The repo seam cache key includes the toolchain name from `RUSTUP_TOOLCHAIN`; `RIPR_TOOLCHAIN` is read in its place when `RUSTUP_TOOLCHAIN` is unset. It selects no toolchain and changes no verdict: a different value only makes cached entries miss and recompute. |
| `RIPR_CFG_FEATURES` | unset | Cache identity only. The value is hashed into the repo seam cache key so runs labeled with different feature sets do not share entries. It does not turn Cargo features or `cfg` evaluation on or off in the analysis. |
| `GITHUB_PR_LABELS`, `PR_LABELS` | empty | Labels for `ripr impacted-evidence` and its xtask counterpart. `GITHUB_PR_LABELS` takes precedence when readable (even if empty); `PR_LABELS` is the fallback. Comma, newline, and semicolon separators are accepted. CLI `--label`/`--labels` add to these labels; the combined set is trimmed, lowercased, deduplicated, and sorted. |

Variables documented with their own surface: the generated CI workflow's
`RIPR_GATE_MODE`, `RIPR_GATE_BASELINE`, `RIPR_COMMENT_MODE`,
`RIPR_UPLOAD_SARIF` and `RIPR_PILOT_TIMEOUT_MS` in
[Adopting in CI](ADOPTING_IN_CI.md) and the [CLI reference](CLI_REFERENCE.md),
and the MCP
server's `RIPR_MCP_TOOLS_LIST` and `RIPR_MCP_TEXT_CONTENT` in
[MCP interop](interop/mcp.md).

Repo seam cache entries that exceed the encoded-byte ceiling, or the
secondary record cap, are stored as a manifest plus shard files, with
cache-store trace status such as
`sharded_ok_seams_135812_shards_7_limit_20000`. Warm loads stitch the shards
only when the manifest and every shard match the current cache key; missing or
corrupt shards are ignored as cache corruption and the run recomputes instead
of using partial evidence. `cargo xtask cache report` summarizes sharded
families, largest shard sets, and orphan or incomplete shard sets. The
`cargo xtask cache gc --dry-run` command still sees sharded entries because
every shard lives under the cache base directory.

File-fact, full classified, classified-shard and corpus-fingerprint
entries carry a domain-separated SHA-256 digest of their typed semantic body.
This binds stored identity and every served field, including source text,
completeness limits, lexical-fallback provenance and shard descriptors. JSON
whitespace/object-key ordering does not affect integrity. Derived
`FileFacts.role_provenance` is skipped by serialization and recomputed.

The integrity generations are file facts `1.11`, full classified `1.18`, compact
classified `0.24`, shards `0.24` and corpus fingerprints `0.3`. Full and
sharded generations move past main's #4597 `1.17` / `0.23` for producer-owned
Integration proposals (#4576); compact stays at main's `0.24` because compact
evidence does not carry that admission. The integrity transition follows the unsigned
nesting-budget generations from #4475. Older unsigned
generations cold-recompute; no source migration is needed. Decoded key/schema
mismatches invalidate before digest checking. Matching current entries with
missing, invalid or mismatching digests are corruption; invalid file facts do
not contribute known-file inventory. Undecodable JSON, including a digest with
the wrong JSON type, remains decode corruption before identity comparison.
Corrupt monolithic entries cannot fall back to shards; absent entries may use
a complete valid matching shard set. One invalid shard rejects the whole set.

These unkeyed checksums do not authenticate a writer able to replace the body
and recompute its digest. This contract does not cover every cache family or
provide provenance signatures. Reuse performs one semantic-body serialization
and SHA-256 operation per envelope; no cache-speed improvement is claimed.

Because a repository could therefore ship a digest-valid entry of its own
(#7780), the seam-fact, classified-seam and file-fact caches refuse every
entry when Git tracks any file under the cache root: the lookup reports an
ignored cache entry naming the condition and the run recomputes. A cache root
outside any Git work tree (for example `RIPR_CACHE_DIR` elsewhere) is
unaffected. When Git cannot answer (dubious ownership, a damaged repository, a
5-second deadline) the cache is refused rather than assumed clean. An
extracted archive carries no Git evidence, so this does not defend against a
planted cache delivered that way. A cache export refuses a tracked source
for the same reason, so it cannot launder tracked entries into an exported
cache. The corpus-fingerprint cache binds its
entries to the checkout path hash and is unchanged.

To relocate the cache to a different directory (e.g., for a read-only
source checkout):

```bash
RIPR_CACHE_DIR=/var/cache/ripr ripr check --root . --format repo-exposure-json
```

The cache is disposable. Deleting it, or running `ripr cache clear --force`,
only makes the next run slower; ripr rebuilds every entry it needs and never
treats a missing entry as evidence. `ripr cache status` reports the resolved
directory, and `ripr cache clear --dry-run` previews what `--force` would
remove. Both honor `RIPR_CACHE_DIR`. In this repository, `cargo xtask cache
report` and `cargo xtask cache gc` honor the same root.

A diff over the changed-line limits is analyzed as a bounded
`limited_partial_scope` partition by default. To analyze a deliberately large
Rust extraction diff whole on a larger runner, raise both the limit and the
partial line budget it clamps:

```bash
RIPR_MAX_DIFF_CHANGED_RUST_LINES=5000 RIPR_PARTIAL_DIFF_LINE_BUDGET=5000 ripr check --root . --diff extraction.diff --json
```

To analyze a subset of an oversized diff instead (generated, vendored or
otherwise uninteresting files in the same PR), narrow the changed files with
repeatable repository-relative `--path` and `--exclude` patterns. A literal
pattern names a file or a directory; a pattern with `*`, `?` or `**` is a glob.
The scope is applied before the size limits, so they measure only the chosen
files:

```bash
ripr check --root . --base origin/main --exclude 'src/generated/**' --exclude vendor
ripr check --root . --base origin/main --path crates/api --path 'src/**/*.rs'
```

Every changed file the scope leaves out is named in a
`requested_scope_excluded` scope note and has no finding. The note is advisory,
so the outcome stays complete when everything in scope was analyzed. A scope that
leaves no changed file fails with `scope_filter_matched_nothing` (exit 2). Rust
files with a generator header (`@generated`, `Code generated ... DO NOT EDIT`,
rust-bindgen), `cargo vendor` crates and a root `target/` directory are already
skipped with a named limitation before the limits apply, without any flag.
`--path` and `--exclude` do not apply to repo-scoped formats. `ripr explain`
and `ripr context` accept the same flags, and a scoped `ripr check` prints
them on its explain, context, and `check --json` drill-in commands so a paste
re-analyzes the same files instead of the full oversized diff.

To reduce full-cache shard counts for a repo on a machine with enough headroom:

```bash
RIPR_REPO_SEAM_CACHE_LIMIT=150000 ripr check --root . --format repo-exposure-json
```

Lane 1 audit reports may still emit limited run states when repo-exposure input
is sampled, timed out, incomplete, stale, runner-failed, or skipped by a
large-cache preflight. Sharding cache files does not turn those limited inputs
into full repo truth.

### `ripr explain`

Renders a single finding in human format, or in the compact agent format with
`--format agent`.

```text
ripr explain [--root PATH] [--base REV] [--worktree | --committed | --diff PATH] [--from PATH]
             [--path GLOB] [--exclude GLOB]
             [--mode MODE] [--no-unchanged-tests] [--perl-facts PATH]
             [--suppression-policy PATH] [--format human|agent] [--quiet]
             [--at] <finding-id | file:line>
```

The trailing positional argument selects the finding. Either form works:

- A finding id, e.g. `probe:src_lib.rs:predicate:bbaa2c25`.
- A `file:line` location, where the file matches the finding's path by exact
  match or path-suffix match.

`--worktree` analyzes staged and unstaged tracked edits, like
`ripr check --worktree`, so a finding listed from uncommitted edits can be
selected. `ripr check --worktree` prints drill-in commands that carry the
flag. It cannot be combined with `--diff` or `--from`; `context` accepts it
the same way. Without `--root`, a `--worktree` lookup resolves the project
root from a subdirectory the way `ripr check` does, and a selector miss
names a `ripr check ... --worktree --json` listing for the same root and base.

### `ripr context`

Emits a compact JSON context packet for one finding.

```text
ripr context [--root PATH] [--base REV] [--worktree | --committed | --diff PATH] [--from PATH]
             [--path GLOB] [--exclude GLOB]
             [--mode MODE] [--no-unchanged-tests] [--perl-facts PATH]
             [--suppression-policy PATH]
             (--at | --finding) <finding-id | file:line>
             [--max-related-tests N] [--json | --format json|json-compact] [--quiet]
```

| Flag | Default | Notes |
| --- | --- | --- |
| `--at SELECTOR` | _(required)_ | Same selector grammar as `explain`. `--finding` is an alias. |
| `--max-related-tests N` | `ripr.toml` `reports.max_related_tests`, otherwise `5` | Caps the number of related tests embedded in the packet. A Rust finding keeps at most 8 rows (one per assertion, so one test can fill two rows), so a larger `N` adds none there; `related_tests_total` counts every match. |
| `--json` | _(off)_ | Accepted for parity with `check` and changes nothing: the output is always JSON. `--format json-compact` removes JSON whitespace. |
| `--quiet` | _(off)_ | Suppresses the stderr progress stream, like `ripr check --quiet`. `explain` accepts it too. Stdout, exit codes and errors are unchanged. |

### `ripr doctor`

```text
ripr doctor [--root PATH] [--json] [--timings] [--quiet] [--profile analysis|source-build]
```

Reports local tooling and workspace shape. Takes no analysis-shaping flags.
For Python roots, doctor checks that the PATH `python` (the interpreter the
printed `python -m pytest` verify route runs, not a standalone `pytest` binary)
can import pytest. It runs `python -c 'import pytest'` from a private empty
directory with `PYTHONSAFEPATH=1` and `PYTHONPATH` unset, so no checkout or temp
directory code runs. It does not start pytest, so a broken pytest entry point
that still imports is not detected. A missing
pytest is an advisory warning and never changes the exit code. When a project
`.venv` or `venv` has pytest installed but PATH `python` does not, the warning
suggests activating the venv before running the printed verify command; the
virtualenv is read statically and never executed.
`--quiet` hides the stderr progress lines; stdout and the exit code are unchanged.
`--profile analysis` (the default) keeps a missing or old toolchain advisory;
`--profile source-build` makes it a failure. See
[Exit codes](EXIT_CODES.md#ripr-doctor-exit-codes).

For source-build diagnosis, `tool_rustc` probes the explicit `RUSTC` executable,
then `CARGO_BUILD_RUSTC` when `RUSTC` is unset, otherwise `rustc` on PATH. A bare
override name uses PATH; an override containing a path separator resolves from
the selected root. Paths containing spaces remain one executable, without shell
expansion. An explicit missing, failing or incompatible compiler fails the check
and names the override to fix or unset. Empty or non-Unicode selected values are
refused rather than replaced by a healthy PATH compiler. This bounded check does
not evaluate Cargo configuration files or compiler wrappers, install a toolchain,
or establish that a build succeeds. The analysis profile keeps its PATH probe.

Use `--json` for the same core checks as the human report when onboarding an
agent, editor, or CI wrapper:

```console
ripr doctor --root . --json
```

The JSON report and the human command share the root-directory, `Cargo.toml`,
configuration, `git`/`cargo`/`rustc`, and language-runtime checks. A `pass`
report exits zero; a `fail` report exits non-zero. This is machine-readable
setup evidence, not a release or analysis gate decision.

The default `--json` document is byte-stable across runs that changed nothing:
the volatile timing fields (the top-level `elapsed_ms` and `segments`, and the
per-entry `elapsed_ms` on checks and runtime probes) are omitted. Pass
`--timings` with `--json` to include them; see
[Output schema](OUTPUT_SCHEMA.md#doctor-volatile-timing-fields-and-stable-output-9807).

The JSON report includes a `runtime_probes` array. Every probe is
`required: false`: `ripr check` parses Python and TypeScript itself and never
runs `python3` or `node`, so a missing runtime does not make the report fail
(#17341). The primary runtime of each detected or enabled language stays on
the compact screen as a `~` line, because the verify commands ripr prints for
that language need it. Optional test and package runners stay behind `-v`.

`doctor` also reports the repository config status for the selected root:

```text
- Config path: /path/to/repo/ripr.toml
- Analysis mode default: deep
- LSP seam diagnostics default: true
✓ Workspace: ... · Config: loaded ripr.toml
```

`ripr doctor -v` additionally prints `Suppressions path: .ripr/suppressions.toml`,
the enabled languages, and the other effective defaults.

When no repo config exists, that is healthy and explicit:

```text
✓ Workspace: ... · Config: not found; using built-in defaults
```

Malformed config makes `doctor` fail with the config path and validation
problem, but `doctor` does not print the config source text.

For an isolated configuration check that does not probe Git, Cargo, or rustc,
use:

```console
ripr config validate --root .
```

This uses the same ancestor-aware loader as analysis. A valid file prints
`✓ ripr.toml valid (<path>)`, naming the discovered file so an ancestor's
config cannot silently stand in for a missing local one; a malformed or
policy-invalid file returns its path-qualified validation error. A missing
`ripr.toml` prints `✓ no ripr.toml found; built-in defaults apply` and
follows the normal built-in-defaults path, including any existing root-level
language detection rules, because that remains the normal first-run
configuration. When those detection rules would refuse the root (for
example, Python project markers in a binary built without the `lang-python`
feature), validate still succeeds and carries the detection note in its
output, because there is no user-written file to fail.

A file with several unknown keys or wrong-typed values reports them together in
a single run, in file order, each with its line and column and a hint where one
applies (an unknown key with no close match lists the expected fields instead),
followed by a count line (#17935). The count reads "at least N" when the list
may be incomplete, for example after 64 errors. A bad array element is removed
on its own, so the elements after it are still checked. Summary surfaces
(`doctor --json`, editor notices) keep the first error only. The loader
removes each rejected entry and checks the rest, so one mistake prints
exactly as it always did. Only structural errors
(unknown keys, wrong value types, wrong table shapes) are collected together.
Checks that run after parsing, such as an unknown severity value, a path rule
or an override's shape, report one error at a time once the structural ones are
fixed, and an entry removed after an error is not checked further, so a key
that is both misplaced and mistyped shows its first problem. An unknown table
(for example `[output]`) is one error, and the keys inside it are not listed.
When the list may be incomplete, the count line says "at least".

`config validate` also checks the suppressions manifest that the config
selects, resolved against `--root` as `ripr check` resolves it. A configured
`[suppressions] path` that does not exist fails, naming the path, and so does
a manifest path, default or configured, that is a dangling link; an absent
default `.ripr/suppressions.toml` stays silent. A present manifest, default or
configured, is parsed with the same parser as `check`, its line-numbered
violations fail the command, and a valid one adds
`✓ suppressions valid (<path>, N entries)` (#15308). The Python-marker
advisory case above loads no config, so it does not check the manifest.

Exact-path keys must also name a file under `--root`, the same base `check`
matches them against:
`analysis.production_like_targets`, each `analysis.test_harnesses[].target`,
and `languages.rust.handwritten_files`, `languages.python.handwritten_files`
and `languages.typescript.handwritten_files`. Analysis treats a path that
names no file as a setting that matches nothing, so a typo would otherwise
switch the setting off without a word. `config validate` lists every missing
entry with its key and fails (#15495). Glob keys such as
`generated_file_patterns` are not checked, because a pattern that matches no
file today is legitimate.

`ripr config show [--root PATH] [--json]` prints what is in effect: the root,
the config file (or built-in defaults), enabled and detected languages,
`analysis.mode`, `analysis.include_unchanged_tests`, `analysis.base_ref`, the
oracle strengths, finding and seam severities, `lsp.seam_diagnostics`,
`lsp.diagnostic_profile`, `reports.max_related_tests`, the suppressions path,
`[typescript]` and any load warnings. The human report also lists
`analysis.production_like_targets`, `analysis.test_harnesses`, the
`[languages.*]` tables, `[perl]`, `[profiles.bun_ub]` and `[[overrides]]` when
the file sets them (a `[perl]` table that sets only `timeout_ms` is not
listed); `--json` keeps those keys either way, with `null`, an empty list or
the default. Both describe the loaded repository configuration,
not flags or environment variables of a later `ripr check`. An invalid config exits 2.

### `ripr lsp`

```text
ripr lsp [--stdio] [--version]
```

| Flag | Default | Notes |
| --- | --- | --- |
| `--stdio` | implicit | Run the language server over stdio LSP framing. This is the only supported transport today. |
| `--version` | _(off)_ | Print the language server version and exit. |

LSP runtime behavior is not configured by CLI flags; clients pass options via
`initializationOptions` (next section), pushed
`workspace/didChangeConfiguration` settings, or — when the client supports it
— the server-originated `workspace/configuration` pull (see
[Configuration pull](#lsp-configuration-pull) below).

## LSP `initializationOptions`

When an LSP client starts `ripr lsp --stdio`, it can shape analysis by sending
an `initializationOptions` object on the `initialize` request. The server
reads seven keys; everything else is ignored. The schema lives in
[`crates/ripr/src/lsp/config.rs`](../crates/ripr/src/lsp/config.rs).

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `baseRef` | string | `ripr.toml` `analysis.base_ref`, otherwise automatic loader base resolution | Git base ref for editor-triggered diffs. An omitted or empty value requests the loader's default-base resolution (which honors `analysis.base_ref`) rather than a hardcoded branch. The VS Code extension defaults `ripr.baseRef` to `""`, so it requests the same resolution unless a user sets a ref. |
| `checkMode` | string | `ripr.toml` `analysis.mode`, otherwise `"draft"` | One of `instant`, `draft`, `fast`, `deep`, `ready`. Unknown values fall back to the repo config/default. |
| `includeUnchangedTests` | boolean | `ripr.toml` `analysis.include_unchanged_tests`, otherwise `true` | Mirror of the CLI's `--no-unchanged-tests` (inverted). |
| `seamDiagnostics` | boolean | `ripr.toml` `lsp.seam_diagnostics`, otherwise `true` | Enables repo seam evidence diagnostics in addition to diff-derived Finding diagnostics. Takes effect only when `diagnosticProfile` is `full`. |
| `diagnosticProfile` | string | `ripr.toml` `lsp.diagnostic_profile`, otherwise `actionable` | `actionable` publishes only producer-backed bounded finding routes; `full` preserves audit/debug finding and seam visibility. Unknown initialization values fall back to the repository/default profile. |
| `gitTimeoutMs` | number | `30000` | Cooperative deadline in milliseconds for each git invocation in the refresh path (Git-input probe and diff load). An exceeded deadline terminates the git process and commits a limited snapshot naming `git_invocation_timeout`; a timed-out probe fails closed as unresolved. Malformed initialization values are ignored (the default stays). No `ripr.toml` slot. |
| `refreshDeadlineMs` | number | `600000` | Physical deadline in milliseconds for one whole refresh analysis attempt. An attempt that exceeds the deadline is cancelled cooperatively at analysis checkpoints and dropped fail-closed with the named `deadline_exceeded` outcome and an "analysis deadline exceeded" progress end — no limited snapshot is committed. A deadline cancel loses to an earlier supersede or client cancel (first-cancel-wins). Values below 100 are rejected and the default stays. Malformed initialization values are ignored (the default stays). No `ripr.toml` slot. |

Initialization options are treated as explicit LSP settings and override
`ripr.toml` when the value is successfully applied. A recognized key with
the wrong JSON type or an unknown literal is ignored without aborting the
session; `session_value_sources` discloses the effective `repo` or
`default` fallback rather than `initialization`, and the server emits one
`window/logMessage` warning naming the rejected key. Defaults match
`CheckInput::default()` when no repo config is present, except that LSP
diagnostics render JSON-shaped data internally.

## LSP configuration pull

When the client advertises `capabilities.workspace.configuration = true`, the
server negotiates **pull mode** (RIPR-SPEC-0136) and requests the bounded
`ripr` section once from the `initialized` handler:

```text
workspace/configuration ← [{ "scopeUri": <selected root URI>, "section": "ripr" }]
```

The section carries the same seven governed keys as `initializationOptions`
(`baseRef`, `checkMode`, `includeUnchangedTests`, `seamDiagnostics`,
`diagnosticProfile`, `gitTimeoutMs`, `refreshDeadlineMs`) and nothing else. The response is
validated before it is
applied; a supported key with the wrong JSON type or an unknown enum literal
fails the whole pull (fail-closed), while unrecognized keys are ignored.

Precedence per governed key in pull mode:

```text
valid pulled setting > initialization option > ripr.toml > built-in default
```

`workspace/didChangeConfiguration` in pull mode does not apply pushed values;
it invalidates the pulled layer and schedules one coalesced re-pull
(responses for a superseded epoch are dropped). A re-pull that leaves the
effective settings unchanged does not reschedule analysis.

Fallback, negotiated from capabilities only (never the client name):

- `pull` — client answers `workspace/configuration`; behavior above.
- `push_fallback` — no pull support, but the client advertises
  `workspace/didChangeConfiguration`; pushed values keep applying as today.
  A pushed value ripr ignores (wrong type, unknown literal, a non-object
  `ripr` section, or a payload that is not an object of ripr settings) is
  reported in the log with the key, its accepted values and the value
  received, and also on screen for clients without the `riprEditor`
  integration. A rejected value falls back to its repository or default
  value and is named once until a push repairs or clears it. A malformed
  payload changes no setting; a malformed `ripr` section changes no setting
  itself, while flat settings beside it still apply.
- `initialization_only` — neither transport; only `initializationOptions`
  apply.

All three transports can supply exactly the same seven governed keys. The
`ripr.collectWorkspaceStatus` payload discloses the negotiated
`configuration_mode`, the per-field source of each governed value
(`pulled` | `initialization` | `repo` | `default`), and the last pull state
(`pending` until the first pull resolves, `deferred` when no single root is
selected, `applied`, or `failed` with a typed kind and recovery route) under
`analysis_status.input_authority`.

## VS Code extension settings

The bundled VS Code extension exposes the settings below under the `ripr.*`
namespace. The full schema lives in
[`editors/vscode/package.json`](../editors/vscode/package.json) under
`contributes.configuration`. The extension is responsible for turning these
into LSP `initializationOptions` and server-launch arguments.

### Server resolution

| Setting | Type | Default | Effect |
| --- | --- | --- | --- |
| `ripr.enabled` | boolean | `true` | Enables the VS Code saved-workspace server, diagnostics, hovers, status, and code actions. Set to `false` for an explicit disabled editor state without starting the language server. |
| `ripr.server.path` | string | `""` | Absolute path to a `ripr` executable. Wins over bundled, downloaded, and `PATH` resolution. |
| `ripr.server.args` | string array | `["lsp", "--stdio"]` | Arguments used to start the language server. |
| `ripr.server.autoDownload` | boolean | `true` | Auto-download a matching server binary when no configured, bundled, cached, or (while `ripr.server.version` is empty) compatible `PATH` one is available. |
| `ripr.server.version` | string | `""` | Pin a specific server version. Empty means match the extension version. |
| `ripr.server.downloadBaseUrl` | string | `""` | Override the server manifest base URL (e.g. internal mirror). Empty uses GitHub Releases. |

For the full resolution order (configured → bundled → cached → first-run
download → `PATH`; an unpinned install checks a compatible `PATH` `ripr` before the
download), see
[Server provisioning](SERVER_PROVISIONING.md).

### Analysis

| Setting | Type | Default | Effect |
| --- | --- | --- | --- |
| `ripr.check.mode` | enum: `inherit` \| `instant` \| `draft` \| `fast` \| `deep` \| `ready` | `inherit` | Editor-side analysis mode. Forwarded as `initializationOptions.checkMode` and the `workspace/configuration` pull only when set in a VS Code settings layer; otherwise `ripr.toml` `analysis.mode` applies. |
| `ripr.baseRef` | string | `""` | Git base ref used by editor diagnostics and the context commands. Forwarded as `initializationOptions.baseRef`; empty resolves the repository default branch like `ripr check`, and the context commands omit `--base`. |
| `ripr.includeUnchangedTests` | `inherit` or boolean | `inherit` | Include unchanged tests as static evidence. Forwarded as `initializationOptions.includeUnchangedTests` and the `workspace/configuration` pull only when set in a VS Code settings layer; otherwise `ripr.toml` `analysis.include_unchanged_tests` applies. |
| `ripr.seamDiagnostics` | `inherit` or boolean | `inherit` | Enable saved-workspace repository seam diagnostics in addition to diff-derived findings. Forwarded as `initializationOptions.seamDiagnostics` only when set in a VS Code settings layer; otherwise `ripr.toml` `lsp.seam_diagnostics` applies. Takes effect only when `ripr.diagnosticProfile` is `full`. |
| `ripr.diagnosticProfile` | enum: `inherit` \| `actionable` \| `full` | `inherit` | Select the bounded actionable or audit/debug diagnostic projection. Forwarded as `initializationOptions.diagnosticProfile` only when set in a VS Code settings layer; otherwise `ripr.toml` `lsp.diagnostic_profile` applies. |
| `ripr.gitTimeoutMs` | number | `30000` | Cooperative per-invocation git deadline for the server refresh path. Served to the server through the `workspace/configuration` pull; an exceeded deadline commits a limited snapshot naming `git_invocation_timeout`. |
| `ripr.refreshDeadlineMs` | number | `600000` | Physical deadline for one whole server refresh analysis attempt. Served to the server through the `workspace/configuration` pull; an exceeded deadline drops the attempt fail-closed with the named `deadline_exceeded` outcome (no limited snapshot is committed). |

The four settings forwarded "only when set" (`ripr.check.mode`,
`ripr.includeUnchangedTests`, `ripr.seamDiagnostics`,
`ripr.diagnosticProfile`) default to `inherit`: the extension sends nothing, so
the `ripr.toml` value applies, or the CLI and direct LSP default when
`ripr.toml` sets none (`draft`, `true`, `true`, `actionable`). Any other choice,
including the one that matches that default, is saved and sent, so it holds
against a different `ripr.toml` value. The Settings editor shows the two
booleans as `inherit`, `on` and `off`; `true` and `false` written in
`settings.json` keep their meaning. When the most specific settings layer that
sets one of these keys says `inherit`, `ripr.toml` decides even if a broader
layer sets a value. `inherit` is an editor value only: the extension never
sends it to the server (#15930).

### Diagnostics

| Setting | Type | Default | Effect |
| --- | --- | --- | --- |
| `ripr.trace.server` | enum: `off` \| `messages` \| `verbose` | `off` | LSP message tracing in the `ripr` output channel. |

### Commands

The extension contributes these command IDs and titles (most are hidden
from the command palette; see the note after the table):

| Command ID | Palette title |
| --- | --- |
| `ripr.restartServer` | ripr: Restart Server |
| `ripr.refreshDiagnostics` | ripr: Refresh Full Analysis |
| `ripr.selectWorkspaceRoot` | ripr: Select Workspace Root |
| `ripr.showOutput` | ripr: Show Output |
| `ripr.showStatus` | ripr: Show Status |
| `ripr.showAttemptStatus` | ripr: Show Repair Attempt Status |
| `ripr.diagnoseSetup` | ripr: Diagnose Setup |
| `ripr.startCurrentRepair` | ripr: Start Current Repair |
| `ripr.startOrContinueRepair` | ripr: Start or Continue Repair |
| `ripr.copyCurrentRepairPacket` | ripr: Copy Current Repair Packet |
| `ripr.copyRepoGapMap` | ripr: Copy Repo Gap Map |
| `ripr.openFirstPrPacket` | ripr: First PR - Open Packet |
| `ripr.copyFirstPrSummary` | ripr: First PR - Copy Summary |
| `ripr.copyFirstPrRepairPacket` | ripr: First PR - Copy Repair Packet |
| `ripr.copyRepairPacketAtCursor` | ripr: Copy Repair Packet at Cursor |
| `ripr.copyFirstPrVerifyCommand` | ripr: First PR - Copy Verify Command |
| `ripr.copyFirstPrReceiptCommand` | ripr: First PR - Copy Result Record Command |
| `ripr.copyFirstPrRegenerationGuidance` | ripr: First PR - Copy Steps to Regenerate Packet |
| `ripr.copyContext` | ripr: Inspect Test Gap - Copy Context |
| `ripr.copySuggestedAssertion` | ripr: Write Targeted Test - Copy Suggested Assertion |
| `ripr.copyTargetedTestBrief` | ripr: Write Targeted Test - Copy Brief |
| `ripr.copyAgentRepairCommand` | ripr: Start Repair - Copy Repair Command |
| `ripr.copyAgentPacketCommand` | ripr: Agent Handoff - Copy Packet Command |
| `ripr.copyAgentBriefCommand` | ripr: Agent Handoff - Copy Brief Command |
| `ripr.copyBeforeSnapshotCommand` | ripr: Verify After Test - Copy Before Snapshot Command |
| `ripr.copyAfterSnapshotCommand` | ripr: Verify After Test - Copy After Snapshot Command |
| `ripr.copyAgentVerifyCommand` | ripr: Verify After Test - Copy Verify Command |
| `ripr.copyAgentReceiptCommand` | ripr: Review Result - Copy Result Record Command |
| `ripr.openRelatedTest` | ripr: Write Targeted Test - Open Best Related Test |
| `ripr.openSettings` | ripr: Open Settings |
| `ripr.copyTopRepairPacket` | ripr: Copy Top Repair Packet |
| `ripr.copyTopVerifyCommand` | ripr: Copy Verify Command (Top Repair Packet) |
| `ripr.copyTopReceiptCommand` | ripr: Copy Result Record Command (Top Repair Packet) |
| `ripr.openReport` | ripr: Open Report |
| `ripr.showTopLimitation` | ripr: Show Main Analysis Limit |
| `ripr.showReceiptStatus` | ripr: Show Result Record Status |
| `ripr.copyReceiptCommand` | ripr: Copy Result Record Command (Result Record Status) |
| `ripr.openAttemptLedger` | ripr: Open Repair Attempt History |
| `ripr.showRouteQuality` | ripr: Show Repair Route Summary |

These are not configured directly. They are surfaced through the command
palette and from LSP code actions when diagnostics carry the required
finding or seam data. The command palette lists the commands that
`editors/vscode/package.json` does not hide with a `commandPalette`
`when: "false"` entry, among them `ripr.restartServer`,
`ripr.refreshDiagnostics`, `ripr.selectWorkspaceRoot`, `ripr.showOutput`,
`ripr.showStatus`, `ripr.diagnoseSetup`, `ripr.openSettings`,
`ripr.startOrContinueRepair` and `ripr.copyRepairPacketAtCursor`. The hidden
ones are reached from ripr code actions and other ripr surfaces; the
payload-bound ones, such as `ripr.copySuggestedAssertion` and
`ripr.openRelatedTest`, only work on a diagnostic's payload (#8586). Repair actions such as
`ripr.copyAgentRepairCommand` require a repair-eligible seam; listing a
command does not make an advisory finding repair eligible.

## Repo policy files

Narrow, durable policy files live under `.ripr/`. They are not suppression
mechanisms in the runtime sense — they are reasoned exceptions to repo-wide
checks, and `cargo xtask check-pr` enforces that every entry has a named
owner and a written reason.

### `.ripr/static-language-allowlist.toml`

This file is read only by this repository's own `cargo xtask` checks. The
`ripr` binary does not read it, so other projects do not need one.

Files allowed to mention prohibited mutation-runtime vocabulary because they
define the language boundary, document calibration plans, or describe agent
rules. Validated by `cargo xtask check-static-language`. Source of truth for
the prohibited terms themselves is `forbidden_static_terms` in
[`xtask/src/main.rs`](../xtask/src/main.rs).

Schema (parsed by `parse_static_language_allowlist` in
[`xtask/src/main.rs`](../xtask/src/main.rs)):

```toml
schema_version = 1

[[allow]]
path = "AGENTS.md"
owner = "maintainers"
reason = "Agent instructions define the static-language boundary and must quote the prohibited terms verbatim."

[[allow]]
glob = "docs/**/*.md"
owner = "docs"
reason = "Nested documentation specs and ADRs may describe static-language policy and future calibration vocabulary."
```

Validation rules (all enforced; violations fail `check-static-language`):

| Rule | Behavior |
| --- | --- |
| `schema_version = 1` required | Missing or other values fail. |
| Exactly one of `path` or `glob` per `[[allow]]` | Both or neither fail. |
| `owner` required, non-blank | Missing or whitespace-only fails. |
| `reason` required, non-blank | Missing or whitespace-only fails. |
| Duplicate matchers | Two entries with the same `path` or `glob` fail. |
| Absolute paths | Entries starting with `/` or matching `<letter>:` fail. |
| Backslash paths | Entries containing `\` fail; use `/` separators. |
| Glob entries scoped | Currently only `docs/*.md` and `docs/**/*.md` are accepted; broader globs like `*.md` or `**/*.md` fail. |
| Exact paths must exist | `path = "..."` entries that don't exist on disk fail at load time. |

A legacy `.ripr/static-language-allowlist.txt` file is explicitly rejected;
the loader fails with a clear migration message if both files are present.

### `.ripr/test_intent.toml`

Positive declarations for intentionally smoke, duplicative, opaque, or
otherwise-special tests. Each declaration carries an `owner`, a written
`reason`, and an `intent` from a closed set. The original `class`
emitted by the test-efficiency report is preserved — intent is additive
metadata, never a replacement.

Validated by `cargo xtask test-efficiency-report` via
`parse_test_intent_manifest` in [`xtask/src/main.rs`](../xtask/src/main.rs).

```toml
schema_version = 1

[[test_intent]]
test = "cli_prints_help"
intent = "smoke"
reason = "CLI startup and help text smoke test."
owner = "devtools"

[[test_intent]]
test = "escapes_json"
path = "crates/ripr/src/output/json/formatter.rs"
intent = "business_case_duplicate"
reason = "These duplicate-looking tests document distinct escaping cases."
owner = "output"
```

Supported `intent` values:

| Intent | Typical use |
| --- | --- |
| `smoke` | Intentional smoke-only test (CLI startup, help text). |
| `business_case_duplicate` | Structurally similar tests that document distinct business cases. |
| `opaque_external_oracle` | Test with an opaque oracle ripr cannot statically inspect. |
| `integration_contract` | End-to-end contract test whose static class varies. |
| `performance_guard` | Test exists to guard a performance characteristic. |
| `documentation_example` | Test exists primarily as a documentation example. |

Validation rules (all enforced; violations fail `test-efficiency-report`):

| Rule | Behavior |
| --- | --- |
| `schema_version = 1` required | Missing or other values fail. |
| `test`, `intent`, `owner`, `reason` required | Missing or whitespace-only values fail. |
| `intent` must be one of the supported values | Unknown intents fail with the supported-list message. |
| `path` optional, repo-relative, slash-separated | Absolute paths and backslash paths fail at parse time. |
| `path` exists on disk | Missing files fail at load time. |
| Duplicate `(test, path)` selectors rejected | First-declared line cited in the violation. |
| Unknown `[[test_intent]]` fields rejected | Catches typos and prevents silent shape drift. |
| Unmatched declarations rejected | A declared `test`/`path` selector that matches no test fails the report. |
| Ambiguous name-only selectors rejected | If `test = "..."` matches multiple entries and no `path` is given, fail and list the candidates. |

`ripr+` uses the `declared_intent` metadata to keep the analyzer's original
class visible while excluding declared intentional test-efficiency findings
from its actionable count. See [Badge policy](BADGE_POLICY.md).

### `.ripr/suppressions.toml`

Accepted exceptions for exposure-gap or test-efficiency findings the team
has agreed to carry as known debt. Suppressed findings remain visible in
detailed reports — they only move from `unsuppressed_*` into `suppressed_*`
in the badge counts.

A changed function or method that already carries cargo-mutants'
`#[mutants::skip]` (or `#[cfg_attr(<predicate>, mutants::skip)]`) needs no
entry here: `ripr check` reads the attribute as an owner opt-out and withholds
that owner's findings (#13819; see [Output schema](OUTPUT_SCHEMA.md)). As in
cargo-mutants, the attribute also counts on a scope that encloses the changed
owner (#13910): an `impl` or `trait` block, an inline `mod name { .. }` at any
depth, or the whole file through an inner `#![mutants::skip]`; JSON names the
scope in `findings[].withheld_scope`. A `#[mutants::skip] mod name;`
declaration is not followed into the module's own file; put
`#![mutants::skip]` at the top of that file instead.

Not every surface honors the opt-out:

- **Left out, with the reason named:** the `ripr check` formats `human`,
  `human-full`, `github`, `missed-txt`, `repo-exposure-json`,
  `repo-exposure-summary-json`, `repo-exposure-md`, `repo-seams-json` and
  `repo-seams-md`, and `ripr check --output-dir`; the MCP tools `ripr_refresh`,
  `ripr_workspace_status` and `ripr_list_gaps` (which omit the finding) and
  `ripr_get_gap`, `ripr_get_repair_card` and `ripr_prepare_repair` (which refuse
  it as `owner_opt_out`); and the language server's
  `ripr.collectWorkspaceStatus` command.
- **Still shown, marked with the reason:** `json`, `json-compact`, `json-terse`
  and `check-findings-json` set `withheld_by` on the finding and leave it out of
  the class counts. `ripr explain` states the withholding (on its first line, or
  in the `stop=` line with `--format agent`). `ripr context` puts
  `owner_mutants_skip` in `stop_reasons` and leaves `recommended_next_step`
  empty.
- **Left out silently or by count only:** `sarif` and `sarif-compact` (a
  `withheld_by_owner_opt_out` count), `agent` (names the reason only when every
  finding is withheld), the `badge-*` and `repo-badge-*` formats (a lower
  count), LSP finding diagnostics with their hover and code lens, and
  `ripr.collectContext` for the finding's id.
- **Still reported, so you can be asked to test the owner:** the `ripr check`
  formats `repo-sarif`, `repo-sarif-compact` and `agent-seam-packets-json`;
  `ripr diff`, `pilot`, `repair`, `continue`, `review-comments` (and
  `annotations` over its output), `gate check` and `gate evaluate` (either can
  block on it), `pr-evidence`, `rerun`, `reports ci-packet`,
  `first-pr --run-chain` and `evidence-health`; `ripr agent repair`, `start`,
  `brief`, `packet`, `card`, `stub`, `status` and `review-summary` (the last two
  by seam ID); and LSP seam diagnostics and their hover (`full` profile).
  Reports built from these outputs can repeat the owner: for example,
  `swarm queue` and `repo-badge-*` with a `--gap-ledger` built from
  `ripr pilot` artifacts still count it.

There is no setting to turn the opt-out off; remove the attribute to see the
findings again.

Validated by `ripr check --format sarif`, `sarif-compact`, `badge-json`, `badge-shields`, `repo-badge-json`, `repo-badge-shields`, the `badge-plus-*` / `repo-badge-plus-*` formats and `repo-exposure-summary-json` (loaded relative to `--root`).
In CI, pass the same file to `ripr check --suppression-policy` and to
`ripr review-comments --suppression-policy .ripr/suppressions.toml`;
`ripr gate evaluate` then reads the suppressed seams as non-blocking. See the
[cargo-mutants CI recipe](FROM_CARGO_MUTANTS.md#suppressing-in-ci).
Schema:

```toml
schema_version = 1

[[suppressions]]
kind = "exposure_gap"
finding_id = "probe:src/pricing.rs:88:predicate"
reason = "Covered by integration test in tests/billing/integration.rs that ripr cannot statically inspect yet."
owner = "billing"
expires = "2027-09-01"
scope = "seam:pricing::threshold"
created_at = "2026-11-01"
last_seen = "2026-12-01"
review_by = "2027-03-01"
expected_visibility = "suppressed_visible"
static_class = "weakly_exposed"
language = "rust"

[[suppressions]]
kind = "test_efficiency"
test = "cli_prints_help"
path = "tests/cli.rs"
reason = "The CLI help smoke test is intentionally broad and covered by CLI contract tests."
owner = "devtools"
```

An exposure-gap suppression may instead select a bounded family by path glob:

```toml
[[suppressions]]
kind = "exposure_gap"
path = "src/generated/**"
static_class = "no_static_path"
reason = "Generated sources are checked by the generator contract."
owner = "code-generation"
```

**A path glob without `static_class` suppresses every exposure class under
it**, including findings added later: `path = "src/**"` alone hides every
exposure gap in `src/`. Keep the glob narrow and pair it with `static_class`.
An entry takes one class, so write one entry per class you intend to suppress.
`ripr review-comments` does not apply a `static_class` entry to its own seams
(see below); to carry a narrowed suppression into review comments and the gate,
pass it the `ripr check --format json` output produced with the same policy as
`--check-output`.

Finding ids hash the parsed expression, so editing a suppressed function
changes its id and silently drops an id-keyed entry. To keep suppressing a
function across edits, select it by owner with an exact `path` plus `function`
(the owner ripr prints: `retry_allowed` or `impl Retry::allowed` in Rust,
`shipping` or `Cart.total` in Python and TypeScript):

```toml
[[suppressions]]
kind = "exposure_gap"
path = "src/retry.rs"
function = "retry_allowed"
reason = "Retry policy is covered by the integration suite."
owner = "team-retry"
expires = "2027-12-31"
```

`owner` stays the team that owns the exception; `function` is the code
identity. Matching is exact on file and function; a missing or ambiguous owner
never matches. A `function` entry without `static_class` covers every seam in that function,
including seams added later, so set `expires` and review it when the function
changes.

When `ripr check --suppression-policy` finds an id-keyed entry that matches
no current finding and is not a known ripr 0.10 id (those get the id that now
selects the same finding instead), its warning names this `path` + `function`
form as the selector that survives edits. Run `ripr check --format json` on
the same diff. In `findings[]`, locate the current finding for the
intended function. When it has a canonical gap and an unambiguous owner,
copy `canonical_gap.file` into `path` and `canonical_gap.owner` into
`function`. Use the literal repository-relative filename if the report
escapes it (for example, `src/rate%.rs` appears as `src/rate%25.rs`).
A filename containing a literal backslash cannot use `path` + `function`,
even on Unix. To suppress the finding, use its current `finding_id`.
A `./`-prefixed `probe.file` is rejected. Omit `static_class` to select
every finding in the function. Keep a valid `static_class` to match only
findings of that class. An id selector ignores this field, but an unknown
value on the new function selector makes the policy invalid. A changed `const` or `static` has no owning function, so
it needs a fresh `finding_id`. `ripr review-comments` reports only expired
entries, not unmatched ones. `ripr policy
suppression-health` lists a `path` + `function` entry under the identity
`<path>::<function>` (for example `src/retry.rs::retry_allowed`).

In `ripr review-comments`, a `finding_id` entry applies only when the id names
exactly one seam of the whole diff-scoped inventory; an id shared with another
seam (even one outside the brief cap), or carrying a collision ordinal, is
reported and not applied. An entry narrowed by `static_class` does not apply
to review-comments seams (their grip classes use a different vocabulary); it
is reported with a warning ("... uses static_class, which does not apply to
review-comments seams; entry not applied") instead of being skipped silently.
A `path` + `function` entry must name the file exactly as the repository
root sees it (`src/retry.rs`, not `./src/retry.rs`). Policy-suppressed
seams still count against the brief cap, which stays disclosed.

`static_class` is optional narrowing for both path-glob and function selectors and must name a
known exposure class. See [the complete example](suppressions.example.toml)
for expiry and policy-health metadata.

Supported `kind` values (closed set): `exposure_gap`, `test_efficiency`.

| Rule | Behavior |
| --- | --- |
| `schema_version = 1` required | Missing or other values fail. |
| `kind`, `owner`, `reason` required and non-blank | Missing or whitespace-only values fail. |
| `kind = "exposure_gap"` requires `finding_id`, a `path` glob, or `path` + `function` | Rejects `test`; `function` needs an exact (non-glob) `path` and cannot combine with `finding_id`; either path selector may narrow by a known `static_class`. |
| `kind = "test_efficiency"` requires `test` | And rejects `finding_id`; `path` is optional for disambiguation. |
| `path` repo-relative, slash-separated | Absolute paths and backslash paths fail at parse time. |
| `expires` ISO `YYYY-MM-DD` if present | Other formats fail at parse time, and so does a day its month does not have (`2027-02-30`). |
| `created_at`, `last_seen`, `review_by` ISO `YYYY-MM-DD` if present | Other formats fail at parse time, and so does a day its month does not have. |
| Unknown fields and table headers rejected | Catches typos. A near-miss field, `kind` or header (`[[suppression]]`, `[suppressions]`) names the valid spelling; keys under an unknown header are not reported again. `[[ suppressions ]]` and a trailing `# comment` after the header are accepted. |
| Duplicate fields rejected | Repeated `schema_version` headers or fields within one entry fail with the original and repeated declaration lines, including empty first values. Fields reused in separate entries remain valid. |
| Duplicate exact selectors rejected | Same `finding_id` (or `(test, path)`, or `(path, function)`) twice fails. This check does not reject duplicate path-glob selectors. |
| Unmatched selectors surface as warnings | Selector that matches no current finding is reported but does not fail the badge. |
| Expired suppressions do **not** apply | They surface as warnings on the badge so silent green-forever debt is impossible. |

Policy-health metadata:

| Field | Meaning |
| --- | --- |
| `scope` | Reviewed scope for the durable exception. Avoid broad values such as `repo`, `workspace`, `global`, `all`, or `*`. |
| `created_at` | Date the durable exception was created. |
| `last_seen` | Date the suppressed finding was last reviewed or observed. |
| `review_by` | Date by which the exception should be reviewed again. |
| `expected_visibility` | Expected reporting treatment, usually `suppressed_visible`. |
| `static_class` | Static evidence class covered by the suppression, such as `weakly_exposed` or `reachable_unrevealed`. |
| `language` | Optional evidence language, such as `rust`, `typescript`, or `python`. |
| `language_status` | Required as `preview` for preview-language suppressions until an explicit policy promotes them. |

`ripr policy suppression-health` reads the same manifest and writes
`target/ripr/reports/suppression-health.json` plus Markdown. It flags missing
owner, missing reason, stale review windows, overbroad scope, unknown
selectors, missing policy-health metadata, and preview-language suppressions
without `language_status = "preview"`. The report is advisory and read-only;
it does not create, delete, apply, or gate suppressions.

Suppressions and `declared_intent` are distinct concerns: intent is a
positive declaration about test purpose; a suppression is an accepted
exception or accepted debt. They can coexist on the same test (suppression
wins for the badge count); the test-efficiency JSON shows both fields
independently.

When suppressions affect the badge, the native JSON `warnings` array
surfaces expired/unmatched selectors. The Shields projection always
remains exactly four fields and never leaks warning text.

## Analysis modes

Modes change how much of the workspace is loaded into the syntax index before
classification. They do **not** change the meaning of any
[exposure class](STATIC_EXPOSURE_MODEL.md#exposure-classes).

The default operator stance is `draft`: enough package-local context for a
useful first scan without whole-workspace cost. `instant` is the cheapest
fast-feedback mode, `fast` currently shares `draft`'s package-local scope, and
`deep` / `ready` are whole-workspace static scans.

| Mode | Index scope | Intended use |
| --- | --- | --- |
| `instant` | Changed Rust files only. | Editor-safe, cheapest feedback. |
| `draft` | Rust files in packages touched by the diff. | Default local CLI scan. |
| `fast` | Same package-local scope as `draft` for now. | Draft PR scan; future bounded graph work lands here. |
| `deep` | All Rust files in the workspace. | Manual or CI scan when wider static evidence is acceptable. |
| `ready` | All Rust files in the workspace. | Static preflight before real mutation confirmation. |

`ready` does not run mutants. It remains static exposure analysis until a
calibration or mutation adapter is explicitly invoked.

## Repo discovery defaults

Repo-mode commands discover Rust files from the selected `--root`, then apply
the analysis mode scope above. Discovery skips directories that are normally
generated, policy-only, fixture-only, or editor/package-manager state:

- `.git`
- `target`
- `.ripr`
- `.direnv`
- `fixtures`
- `node_modules`

When repo seam inventory decides whether a Rust file is production code, it also
excludes tests, examples, benches, `target`, top-level fixtures, editor
extension code, package-manager directories, and `xtask` automation. Test files
can still be indexed as evidence when `include_unchanged_tests = true`; they are
not treated as production seams.

## Output formats

Analysis formats, diff-scoped:

| Format | Selector | When to use |
| --- | --- | --- |
| `human` | default, or `--format human` / `--format text` | Local terminal review: one bounded `Start here:` route. |
| `human-full` | `--format human-full` | Exhaustive evidence, including the findings `human` omits. |
| `json` | `--json` or `--format json` | Tools, editors, CI, agents. Versioned via `schema_version`. See [Output schema](OUTPUT_SCHEMA.md). |
| `json-compact` | `--format json-compact` | The same document as `json` with insignificant whitespace removed. |
| `json-terse` | `--format json-terse` | The same findings with repeated evidence prose coded against a legend at the head of the document. |
| `agent` | `--format agent` | Compact report for a coding agent. |
| `missed-txt` | `--format missed-txt` | One sorted `path:line:col` line per actionable gap; nothing for `exposed` findings. |
| `github` | `--format github` | GitHub Actions annotations. |
| `sarif` | `--format sarif` | SARIF consumers, including GitHub code scanning. |
| `sarif-compact` | `--format sarif-compact` | Bounded, minified SARIF. |
| `check-findings-json` | `--format check-findings-json` | Identified snapshot that `ripr agent verify` reads. |

Terminal behavior of `human` and `human-full`: the report on stdout carries
no ANSI styling unless the shared styling policy allows it (ADR 0029).
`--color auto` (or `RIPR_COLOR=auto`, the default) styles only on a
terminal, `always` styles even when redirected, and `never` never styles;
the flag wins over the environment variable, and `NO_COLOR` (any value)
turns styling off under every choice. Styling touches only ripr-owned structural
tokens after terminal escaping; repository text is never painted, machine
formats are never styled, and a line's meaning never depends on its color.
Pagers and redirected stdout therefore see plain bytes unless the user
explicitly opted into `always`. Progress and heartbeat lines go to
stderr only (silence them with `--quiet` or `RIPR_QUIET`). Wrapped advisory
notes break at a fixed 100 columns, never the detected terminal width; other
lines, such as commands and paths, are not wrapped. With styling off (the
default off-terminal), the report is byte-identical in a terminal, in CI
logs, in goldens and in an agent's captured output (#7442).

Badge formats, diff-scoped, for PR and CI artifacts only: `badge-json`,
`badge-shields`, `badge-plus-json`, `badge-plus-shields`. These are not public
README, crate-page, or store headline authority.

Badge formats, repo-scoped, for public baseline status: `repo-badge-json`,
`repo-badge-shields`, `repo-badge-plus-json`, `repo-badge-plus-shields`. They
use canonical actionable gaps by default, or explicit gap-decision-ledger
projection targets when `--gap-ledger` is supplied.

Repo-scope formats, rendered against the full repo baseline rather than a diff:
`repo-seams-json`, `repo-seams-md`, `repo-exposure-json`,
`repo-exposure-summary-json`, `repo-exposure-md`, `repo-sarif`,
`repo-sarif-compact`.

Agent format, machine-readable repair evidence: `agent-seam-packets-json`.

The `badge-plus-*` and `repo-badge-plus-*` formats read
`target/ripr/reports/test-efficiency.json` when present; missing input renders a
neutral "needs test-efficiency" badge and warns on stderr. See
[Badge adoption](BADGE_ADOPTION.md).

The `context` command's output is always JSON: `--json` and `--format json`
are accepted for parity with `check`, and `--format json-compact` removes JSON
whitespace. Any other `--format` value is a usage error (exit 2).

## `ripr.toml`

`ripr` starts config discovery at the root passed by `--root` or by the LSP
initialization root, then walks upward for the nearest `ripr.toml`. Discovery
stops after checking an ancestor with a Cargo `[workspace]` table or at a `.git`
boundary. Implicit `ripr check` first rebinds that selected root to the enclosing
workspace when one exists, so a `ripr.toml` sitting in the invocation directory
is not a candidate. `check` then warns on stderr when that closer file exists
and differs from the loaded config, naming the skipped directory entry and
`--root .` recovery; `doctor` and `pilot` take the same workspace walk and
print the same warning. Missing config is
normal and preserves current built-in defaults. Unknown keys are errors so
policy typos do not silently change analysis intent.

Enumerated values (`mode`, the oracle strengths, the severities,
`[languages] enabled`, `[lsp] diagnostic_profile` and `[perl] producer`) are
lowercase and case-sensitive: `mode = "Draft"` is
an error, not `draft`. When a rejected value is an accepted one in another
case, padded with spaces, or a small typo, the error ends with
`(did you mean ...?)` naming the accepted spelling. A value that differs only
in its word separator names the hyphenated spelling: `producer = "perl_lsp"`
suggests `perl-lsp`, not the equally close `perllsp`.

The example file ([`ripr.toml.example`](../ripr.toml.example)) is kept in sync
with the supported v1 shape.

`ripr init` generates a profile aligned with
[RIPR-SPEC-0009](specs/RIPR-SPEC-0009-defaults-first-adoption.md). That
generated profile is a materialized policy file, not an activation step: it
records the same built-in defaults so a team can review, commit, and tune
them. It does not enable runtime mutation execution or CI blocking policy.

### `[analysis]`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `mode` | enum: `instant` \| `draft` \| `fast` \| `deep` \| `ready` | `draft` | Default analysis mode when not set by a CLI flag or LSP initialization option. MCP `ripr_refresh` uses it too, since it takes no mode argument. |
| `include_unchanged_tests` | boolean | `true` | Whether unchanged tests may be indexed as static evidence. Applies to `ripr check`, the LSP and MCP `ripr_refresh` alike. |
| `base_ref` | string (a Git ref) | _(unset — automatic resolution)_ | Persistent default comparison base (#17771), for a repository whose trunk is neither `main` nor `master` and has no `origin/HEAD`. See [Default base](#default-base). |
| `production_like_targets` | array of repository-relative paths | `[]` (empty — no opt-in) | Workspace-relative targets opted in as production-like test infrastructure (#3283, RIPR-SPEC-0153): analyzed as production behavior rather than test evidence. Paths must be repository-relative with `/` separators — backslashes, drive/scheme prefixes, leading `/`, and `..` escape fail closed at parse time. |
| `test_harnesses` | array of `[[analysis.test_harnesses]]` tables | `[]` (empty — no registration recognized) | Repository-governed test-harness registrations (#3532, RIPR-SPEC-0153). Registration is explicit configuration only: without an entry, no custom harness or registered test producer is recognized. See `[analysis.test_harnesses]` entries below. |

#### Default base

When no `--base` or `--diff` names a comparison base, `ripr check`, `pilot`,
`diff`, `doctor` (its base-readiness line), the language server and MCP
`ripr_refresh` all pick it in one place, in this order:

1. `analysis.base_ref` from `ripr.toml`, when set;
2. otherwise the first of `origin/HEAD`, `origin/main`, `origin/master`, `main`,
   `master` that exists.

An explicit `--base`/`--diff` (or the editor's `baseRef` setting) always wins.
CI does not choose a base: a pull-request job uses the same default as a local
run (#17756). A configured ref that does not resolve is refused, never skipped
for the automatic search: the message names `analysis.base_ref` and says it
came from `ripr.toml` (it does not print the file's path), and gives a repair:
`git fetch origin refs/heads/<branch>:refs/remotes/origin/<branch>` for an
`origin/<branch>` value, or for a bare name
`git fetch origin refs/heads/<branch>:refs/heads/<branch>` or
`analysis.base_ref = "origin/<branch>"` after the first fetch above (the explicit
destination matters: a plain `git fetch origin <branch>` writes only `FETCH_HEAD`
in a single-branch clone), plus correcting or removing the key. The commands
carry `git -C <root>` when `--root` is not the current directory. When no base resolves automatically, the
refusal also points at `analysis.base_ref` as the persistent fix. `ripr check` prints one stderr line naming the base
and the `ripr.toml` key when the configured base is in use.

```toml
[analysis]
base_ref = "develop"   # or "origin/develop"
```

#### `[analysis.test_harnesses]` entries

Each registration names one exact Cargo target and one exact harness family.
Unknown kinds or adapters, a kind/adapter mismatch, duplicate
`registration_id` or `target` values, or a non-exact `marker` are config
errors that fail closed at parse time.

| Field | Type | Allowed values | Effect |
| --- | --- | --- | --- |
| `registration_id` | string | unique across registrations | Stable identifier named in limitations and subject provenance. |
| `target` | repository-relative path | one unique target file per registration | Exact workspace-relative Cargo target file the registration claims. |
| `kind` | enum | `custom_harness` \| `registered_attribute` | `custom_harness`: a `[[test]]` target with `harness = false`, evidence role file-wide. `registered_attribute`: a test-producing attribute applied to functions inside one exact target file. |
| `adapter` | enum | `libtest_mimic_v1` \| `exact_attribute_v1` | Adapter generation bound to the kind: `libtest_mimic_v1` supports `custom_harness`; `exact_attribute_v1` supports `registered_attribute`. |
| `marker` | exact identifier path | e.g. `libtest_mimic`, `myco::contract_test` | Exact source marker: the harness crate path for `custom_harness` or the exact attribute path for `registered_attribute`. Prefix/suffix lookalikes never match. |

A registration classifies source and describes a selector route; it cannot
execute anything during passive analysis and grants no process, network,
edit, GitHub, or publication capability.

Both `production_like_targets` and `test_harnesses` are opt-in keys with
empty defaults, so the generated `ripr.toml.example` profile (which
materializes built-in defaults only, per the `ripr.toml` section above) does
not list them.

### `[oracles]`

These settings adjust repo policy for oracle shapes whose strength can vary by
team convention. Exact value and exact error-variant assertions remain strong;
smoke-only assertions remain smoke.

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `snapshot_strength` | enum: `strong` \| `medium` \| `weak` \| `smoke` \| `none` \| `unknown` | `medium` | Strength assigned to snapshot-style oracles. |
| `mock_expectation_strength` | same enum | `medium` | Strength assigned to mock/side-effect expectation oracles. |
| `broad_error_strength` | same enum | `weak` | Strength assigned to broad error checks such as `is_err()`. |

### `[[overrides]]`

Optional. Absent or empty means every crate uses the repo-wide `[severity]`
and `[oracles]` values — existing configs stay byte-identical. Each row
selects **exactly one** of `crate` or `path` and overrides **only** nested
`severity` and/or `oracles` fields; unspecified nested keys keep the
repo-wide value. Other `ripr.toml` sections cannot be overridden here.

| Field | Type | Effect |
| --- | --- | --- |
| `crate` | Cargo package name | Matches one workspace package (`letters`, digits, `_`, `-`). Unknown names fail closed at load with a diagnostic that lists known packages. |
| `path` | repository-relative glob | Matches `/`-separated paths with `*`, `?`, and `**` (the same dialect as generated-file patterns). |
| `severity` | table | Partial `[severity.findings]` / `[severity.seams]` overlay. Render-only, like repo-wide severity. |
| `oracles` | table | Partial `[oracles]` overlay. Finding-affecting: it joins the check-artifact config identity. |

Resolution: the most specific matching row wins, otherwise the repo-wide
default. A `crate` selector outranks a `path` glob. Among path globs, more
literal path segments win. Equal specificity keeps the later matching row;
that later-row order is part of the oracle overlay identity, so swapping two
equally specific oracle rows is a finding-affecting change.

Crate names resolve from the `Cargo.toml` workspace that owns the discovered
`ripr.toml` (including nested `members` globs such as `crates/*/plugins/*`,
and `workspace.exclude`). A crate selector applies to that package's files
only; nested workspace packages keep their own match. Unknown names fail
closed at load, including `--candidate-tree` runs, which bind names against
manifests in that immutable tree rather than the worktree.

Oracle overlays apply on the Rust adapter, which is the only language adapter
that currently consumes `[oracles]` / `OraclePolicy`. Python, TypeScript, and
Perl adapters ignore `OraclePolicy` today (repo-wide and overlay alike).
Severity overlays still apply at render time for every language.

```toml
[severity.findings]
weakly_exposed = "warning"

[[overrides]]
crate = "xtask"
severity.findings.weakly_exposed = "note"

[[overrides]]
path = "crates/preview/**"
oracles.snapshot_strength = "weak"
```

`ripr init` still writes defaults only; it does not add `[[overrides]]`.

### `[severity.findings]`

Finding severities affect human output, JSON `severity`, GitHub annotations,
SARIF finding result levels, the `severity` field of `ripr context` packets,
and LSP Finding diagnostics. Valid values are `info`,
`warning`, and `note`. Use suppressions for accepted debt; Finding severities
cannot be `off`, except `exposed` (#17602): an exposed finding is positive
evidence, not debt, so `exposed = "off"` keeps exposed findings out of SARIF
results, GitHub annotations and LSP diagnostics (where code scanning would
otherwise open a `note` alert for each). Human output, JSON
and `ripr context` still list the finding, with `severity` `off`. The same
rule applies inside `[[overrides]]`.

`warning` is the only stronger level. `info` and `note` render the same way
everywhere a level is shown: a GitHub `notice` annotation, a SARIF `note`
result and an LSP Information diagnostic. The configured word itself is still
printed in human output and JSON `severity`. A configured `warning` is shown
at note level for base-side evidence or an unconfirmed test link (a
`weakly_exposed` or `reachable_unrevealed` finding whose reach is not
established, or an `infection_unknown` finding whose reach is not `yes`,
#18971): `note` in human output, a GitHub `notice` annotation, a SARIF
`note` result and an LSP Information diagnostic, so neither CI nor the editor
reports an analyzer limit as a test gap (#17756). JSON `severity` keeps the
configured word. In `ripr agent brief` seam ordering, `info` sorts ahead of `note`.

| Key | Default |
| --- | --- |
| `exposed` | `info` |
| `weakly_exposed` | `warning` |
| `reachable_unrevealed` | `warning` |
| `no_static_path` | `warning` |
| `infection_unknown` | `warning` |
| `propagation_unknown` | `note` |
| `static_unknown` | `note` |

### `[severity.seams]`

Seam severities apply to LSP seam diagnostics, SARIF seam results, the seam
`severity` field in `review-comments` output, and agent results: agent-brief
seam selection and its `severity` field, `ripr agent start` and `ripr agent
card`. Valid values are `off`, `info`, `warning`, and `note`; as for findings,
`info` and `note` give the same LSP and SARIF level. A class set to `off` publishes no LSP diagnostic or SARIF result and is
left out of agent results with the omission reason named (agent start and agent
card refuse it); `review-comments` output still lists it, labelled `off`.
`ripr check` findings use `[severity.findings]`.

| Key | Default |
| --- | --- |
| `strongly_gripped` | `off` |
| `weakly_gripped` | `warning` |
| `ungripped` | `warning` |
| `reachable_unrevealed` | `warning` |
| `activation_unknown` | `info` |
| `propagation_unknown` | `info` |
| `observation_unknown` | `info` |
| `discrimination_unknown` | `info` |
| `opaque` | `info` |
| `intentional` | `off` |
| `suppressed` | `off` |

### `[lsp]`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `seam_diagnostics` | boolean | `true` | Default for bounded saved-workspace repo seam diagnostics. LSP `initializationOptions.seamDiagnostics` still wins. |
| `diagnostic_profile` | enum: `actionable` \| `full` | `actionable` | `actionable` suppresses exposed, unknown, opaque, and route-less diagnostics (route-less: no named missing discriminator or no related-test fix site; the predicate is the same for every language, though a Python finding that declares a suggested test resolves its fix site only through that declaration, and the suppressed gap is named in `ripr/listActionableItems` `hidden_gaps`, which covers only the `weakly_exposed`, `reachable_unrevealed`, and `no_static_path` classes); `full` preserves the audit/debug projection. LSP `initializationOptions.diagnosticProfile` still wins. |

### `[reports]`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `max_related_tests` | integer ≥ 1 | `5` | Default cap for context packets and server-side collect-context commands. `0` is rejected at parse time with a named error — it would silently empty `related_tests` in every packet; remove the key for the default. The explicit `--max-related-tests 0` render cap is a separate, per-invocation contract. |

### `[suppressions]`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `path` | repo-relative path | `.ripr/suppressions.toml` | `ripr check --format sarif`, `sarif-compact`, `badge-json`, `badge-shields`, `repo-badge-json`, `repo-badge-shields`, the `badge-plus-*` / `repo-badge-plus-*` formats and `repo-exposure-summary-json` apply suppressions from this path; for `sarif` and `sarif-compact`, `--suppression-policy` replaces it for the run. The repo formats match entries against repo seams, which have no finding class, so an entry with `static_class` is not applied there and is named in `warnings`. The other findings formats leave the file unapplied unless `--suppression-policy` names a policy; human, human-full, JSON, JSON-compact, GitHub and missed-txt mention a detected `.ripr/suppressions.toml` (the default path only) on stderr; `agent` does not mention it on stderr but discloses an explicit `--suppression-policy` on stdout `policy=` lines. Absolute paths, `..`, and backslashes are rejected. |

### `[languages]`

A `package.json` beside JavaScript or TypeScript source under `resources/`, the
layout of a Laravel app, selects `typescript` in the same way as one beside
`src/` or `lib/`.

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `enabled` | array of strings | `["rust"]`, plus detected preview languages whenever no `enabled` list is set: with no `ripr.toml` (at the root or any ancestor up to the repository boundary), or a `ripr.toml` that does not set `enabled` (for example one that only tunes severities), `["rust", "python"]` when Python project markers (`pyproject.toml`, `setup.py`, `setup.cfg`, `requirements.txt`, `pytest.ini`, `tox.ini`, `noxfile.py`) or detectable non-generated `.py` files under root `src/`, `tests/` or `test/` are found, plus `typescript` when a `tsconfig.json`, `jsconfig.json`, `deno.json` or `deno.jsonc` (a Deno project, with or without a `package.json`), or detectable non-generated, non-declaration `.ts`, `.tsx`, `.mts` or `.cts` files under `src/` or `tests/`, are found at the root, in a directory one level below it, or in a `packages/*`, `apps/*`, `libs/*` or `libraries/*` package (vendored and excluded directories never count; below the root, hidden directories do not count either; `package.json` alone, or tooling config files such as `eslint.config.js`, does not select it; a root with a `package.json` and JavaScript or TypeScript source at the root or under `src/`, `lib/`, `test/`, `tests/` or `__tests__/` does, including beside a Python project, and so does a `packages/*`, `apps/*`, `libs/*` or `libraries/*` package shaped that way, which is how a JavaScript-only workspace is selected; beside a `Cargo.toml`, only the root and `src/` count, because Rust `tests/` hold integration tests and fixtures). Set `enabled = ["rust"]` in `ripr.toml` to keep Python preview off, and TypeScript preview off too; an explicit `enabled` list replaces detection. | Language adapters the analysis pipeline will dispatch to. Valid values: `rust`, `typescript`, `javascript` (alias for `typescript`; listing both is a duplicate), `python`, `perl`. Unknown values and duplicate entries are rejected. An empty list is accepted and turns every adapter off: `ripr doctor` reports each language as not enabled and `ripr check` lists each changed source file as not analyzed; `ripr config validate` and `ripr doctor` warn about it and name the fix. TypeScript covers `.ts`, `.tsx`, `.mts`, `.cts`, `.js`, `.jsx`, `.mjs`, and `.cjs`; Python covers `.py`. Perl consumes externally-produced `ripr-perl-facts-v1` packets and does not parse Perl source directly. Supply one with `--perl-facts <path>`, or configure a managed exporter under `[perl]`; without a packet or available exporter, Perl analysis is unavailable. `perl` is accepted only by a ripr built with Cargo feature `lang-perl`; default builds reject it at config load. Rust remains the reference adapter and the only adapter that may be `stable` per [RIPR-SPEC-0026](specs/RIPR-SPEC-0026-language-adapter-contract.md); TypeScript, Python, and Perl remain preview adapters. See [Support Tiers](status/SUPPORT_TIERS.md) and Campaign 31, #1379. |

Detection also turns Python on when Python packages (`pyproject.toml`,
`setup.py`, `setup.cfg` or `pytest.ini`) sit up to three directories below the
root, as in `libs/core/pyproject.toml`. Below a Rust, TypeScript or JavaScript
root, such as `Cargo.toml` with `python/pyproject.toml`, a package inside a
test, fixture, example, benchmark, template, documentation or `third_party`
directory does not count. A change that touches no Python file does not run the
Python analysis.

`[languages.rust]` configures the stable Rust adapter:

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `generated_file_patterns` | array of strings | `[]` | Additional Rust generated-source globs. Built-in generated names and `gen/`, `generated/`, and `out/` directories below a `src` directory (such as `src/gen/` or `crates/api/src/generated/`) remain excluded unless their exact path is in `handwritten_files`. Files whose first five lines carry an `@generated`, rust-bindgen, or `Code generated ... DO NOT EDIT` comment, and `cargo vendor` crates (directories holding `.cargo-checksum.json`) remain excluded. Diff checks name files matching these patterns in a `requested_scope_excluded` scope note on a complete outcome; the built-in skips stay a partial `language_scope_unsupported` limitation. A pattern without `/` matches any filename; a pattern with `/` matches the repository-relative path. `*` matches within one path segment, `?` matches one character, and `**` matches zero or more path segments. Empty, duplicate, absolute, parent-traversing, drive-prefixed, and backslash-containing patterns are rejected. |
| `handwritten_files` | array of exact paths | `[]` | Repository-relative `.rs` files to analyze despite a built-in generated filename or directory convention. Explicit `generated_file_patterns`, generator headers and vendor markers still exclude them. Leading `./`, internal `.` and repeated `/` are normalized; order is immaterial. Empty, duplicate after normalization, absolute, parent-traversing, drive-prefixed, backslash-containing, control-character, non-Rust and glob paths are rejected. |

Files your `.gitattributes` marks `linguist-generated` or `linguist-vendored`
(GitHub Linguist's attributes, the ones that collapse a file in a pull-request
diff) are left out of diff checks in every language, with no ripr.toml setting.
They are named in a `requested_scope_excluded` scope note on a complete outcome,
like `generated_file_patterns`. `ripr check --committed` reads the attributes at
`HEAD`; a worktree check reads the working tree's. To analyze a marked file,
unset the attribute for it (`path/to/file -linguist-generated`). If Git cannot
resolve attributes, every file stays analyzed.

For example, a hand-written test of generated workflows can keep its filename:

```toml
[languages.rust]
handwritten_files = ["tests/generated_workflow.rs"]
```

This declaration changes source discovery for diff checks and repository seam
inventory; it does not grant edit-cage permission or certify an assertion's
execution or strength. Unlisted convention-matching files remain excluded. Recovery suggests the opt-in
only for naming-only exclusions; files with stronger markers receive a refusal
to override those markers instead.
If an explicit glob or a real generator/vendor marker also matches, remove only
an inaccurate declaration or marker; `handwritten_files` does not override it.
The selected source corpus participates in cache identity, and this setting is
finding-affecting config for artifact/receipt comparison. Rerun analysis after
changing it; do not reuse an old excluded-source receipt as complete evidence.

`[languages.python]` and `[languages.typescript]` configure the preview
adapters:

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `handwritten_files` | array of exact paths | `[]` | Repository-relative files to analyze even though a path component matches the adapter's built-in excluded-directory conventions (`.git`, `target`, `node_modules`, virtualenvs, `site-packages`, caches, and build-output names such as `build/`, `dist/` and, for TypeScript, `out/`), and past the diff-only non-product rules: TypeScript `docs/`, tool configuration scripts and files under the repository-root `scripts/` directory; Python Sphinx `docs/conf.py`, `typing_tests/` and the repository-root `setup.py`/`noxfile.py` (a nested one, such as a package module named `setup.py`, stays a finding subject). Python declarations must name `.py` files; TypeScript declarations must name one of the routed TypeScript/JavaScript extensions (`.ts`, `.tsx`, `.js`, `.jsx`, `.mts`, `.cts`, `.mjs`, `.cjs`). Exact paths only — globs are rejected. Generated-name conventions still exclude a declared path. The override applies to diff checks; repo-scope exposure remains convention-scoped. |
| `excluded_file_patterns` | array of strings | `[]` | Additional repository-relative globs omitted from preview-language indexing during diff checks (#5380). Uses the same `/`-separated glob dialect as `[languages.rust] generated_file_patterns`. Files it leaves out are named in a `requested_scope_excluded` scope note on a complete outcome. Parse-budget refusals on paths that look like fixture or data files point here instead of advising a source rewrite. |

For example, a project that keeps hand-written Python source under a `build/`
package can admit it:

```toml
[languages.python]
handwritten_files = ["build/lib/pipeline.py"]
```

To keep syntax-highlighted or other fixture trees out of Python preview indexing:

```toml
[languages.python]
excluded_file_patterns = ["tests/syntax-tests/**"]
```

When a changed file is still skipped by these conventions, the run's
`language_scope_unsupported` limitation names this opt-in instead of advising a
bare retry that cannot change the outcome (#7386).

For example:

```toml
[languages]
enabled = ["rust"]

[languages.rust]
generated_file_patterns = ["*.gen.rs", "src/generated/**/*.rs"]
```

`[languages]` controls runtime routing for the selected repository. The `ripr`
binary must also be built with the corresponding adapter feature. The default
published build includes the preview adapter features, while a Rust-only build
can omit them:

```bash
cargo build -p ripr --no-default-features --features lang-rust
```

If repo config enables a language that is not available in the current binary,
configuration fails closed with a message naming the missing Cargo feature,
for example `lang-python`. The editor reports that configuration problem
instead of publishing phantom preview diagnostics.

### `[typescript]`

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `resolve_tsconfig_paths` | boolean | `true` | Resolve TypeScript path aliases from `tsconfig.json` or `jsconfig.json` during owner-to-test discovery; set `false` to leave aliased imports unresolved (they then stay `no_static_path` with the `typescript_path_alias_unresolved` disclosure). Imports of an in-workspace package by its own name (`@scope/pkg/sub`) resolve through that package's `package.json` without this setting. |

### `[perl]`

Perl is a fact-packet consumer. It does not parse `.pm`, `.pl`, `.t`, or `.psgi`
source directly. Use either an explicit packet or a managed exporter:

> **Availability:** no released ripr build plus exporter combination analyzes
> Perl yet. Perl analysis needs both a ripr binary built with Cargo feature
> `lang-perl` (`cargo install ripr --features lang-perl`; default builds reject
> `perl` in `[languages] enabled`) and a compatible fact exporter. The canonical
> exporter, `perl-ripr-facts`, is not yet published, and the published
> `perllsp` binary does not accept the managed `ripr-facts` argv. `ripr doctor`
> probes the exporter's `ripr-facts` capability and reports an incompatible
> binary as such.

```bash
ripr check --perl-facts target/ripr/reports/perl-facts.json
```

```toml
[perl]
producer = "perl-ripr-facts"
# `perllsp` and `perl-lsp` are accepted compatibility wrappers.
```

Managed mode invokes the configured external exporter when it is available;
otherwise the Perl language run is reported as unavailable while other enabled
languages continue. The accepted managed producer values are
`perl-ripr-facts`, `perllsp`, and `perl-lsp`.

An explicit `[languages] enabled` list that leaves `perl` out switches managed
mode off (#20507): the exporter is not run, the result carries no Perl
limitation, and `ripr check`, `ripr doctor` and `ripr config validate` warn
that `[perl] producer` has no effect. Without an explicit list the `producer`
key is itself the opt-in. `--perl-facts` is not affected.

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `producer` | string | none | Selects managed producer mode. Accepted values are `perl-ripr-facts`, `perllsp`, and `perl-lsp`. Unknown values fail at parse time with a key-named error. |
| `executable` | path | `perl-ripr-facts` on PATH for the canonical producer; `perllsp` on PATH for `perllsp`/`perl-lsp` | Overrides the Perl facts exporter executable path in managed mode, but only when the user running ripr sets `RIPR_ALLOW_REPO_PERL_EXECUTABLE=1`; without it ripr ignores the key, says so, and uses the PATH default, so a cloned repository cannot choose a program for `ripr check`, `ripr doctor` or `ripr lsp` to run. No producer is invoked merely because a default executable exists. |
| `timeout_ms` | integer ≥ 1 | `30000` | Maximum time in milliseconds for the managed producer invocation. `0` is rejected at parse time with a named error — it does not disable the timeout; remove the key for the default. |
| `cache_dir` | path | `target/ripr/perl-facts` | Directory for generated Perl fact packets in managed mode. Must be a repository-relative path without `..`; an absolute or escaping path is a config error. |

`executable` must be nonempty and contain no NUL characters. These invalid
values fail configuration validation even when the executable opt-in is unset.
Other executable paths retain their exact spelling, including spaces, Unicode,
absolute paths and platform separators; validation does not probe their existence.
Remove the key to use the producer's default exporter.

A timed-out or failed managed export does not replace the previous published
packet. Each invocation stages its output separately. Once its process has
settled, ripr discards that invocation's partial packet; a cleanup blocker is
preserved and named in the failure diagnostic. Forced interruption or
unconfirmed process cleanup can retain staging, which a subsequent invocation
does not consume.
If staging cleanup fails after successful publication, ripr names the retained
staging in a warning and consumes the published packet normally.

To evaluate preview languages, keep Rust enabled and add only the preview
adapters the repo wants to inspect:

```toml
[languages]
enabled = ["rust", "typescript", "python"]
```

### `[profiles.bun_ub]`

The Bun UB profile is an opt-in advisory profile for Bun stable-byte review.
It records where TypeScript-family integration tests and Bun bridge hints live,
for operators running the calibrated Blob / ArrayBuffer cross-language preview.
Only `ripr doctor` reads it today, and reports it with `--verbose` or `--json`
(plain `ripr doctor` does not): analysis does not consult these values, and
the Bun bridge preview uses its own built-in test paths and bridge profile.

```toml
[languages]
enabled = ["rust", "typescript"]

[profiles.bun_ub]
test_roots = [
  "test/js/**/*.test.ts",
  "test/js/**/*.test.js",
]
bridge_hints = "ripr.bun.bridge.toml"
```

| Key | Type | Default | Effect |
| --- | --- | --- | --- |
| `test_roots` | non-empty array of repo-relative glob strings | none; required when the profile is present | Records the TypeScript-family Bun integration test globs; `ripr doctor --verbose` reports them. Analysis does not read this list. JavaScript test files are covered by the `typescript` adapter. |
| `bridge_hints` | repo-relative path | none; required when the profile is present | Records the opt-in Bun TS-to-Rust bridge-hint file path; `ripr doctor --verbose` reports it. Analysis does not load this file. |

This profile is read-only configuration. It does not enable TypeScript by
itself, run `tsc`, start `tsserver`, execute Bun/Jest/Vitest, generate tests,
edit source, contribute to gates, badges, baselines, or RIPR Zero, or promote
TypeScript/JavaScript out of preview. `ripr doctor --verbose` reports whether the profile
is configured and repeats that authority boundary.

See [Language adapter preview workflow](LANGUAGE_ADAPTER_PREVIEW.md) for how to
read preview labels, static limits, generated-CI grouping, editor projection,
and rollback. See the
[Bun UB TypeScript preview runbook](BUN_UB_TYPESCRIPT_PREVIEW_RUNBOOK.md) for
the calibrated stable-byte review loop and the exact advisory actions for
missing discriminators, token-only evidence, unknown bridges, and unresolved
FFI panic-boundary visibility.

### Worked example

```toml
[analysis]
mode = "draft"
include_unchanged_tests = true

[oracles]
snapshot_strength = "medium"
mock_expectation_strength = "medium"
broad_error_strength = "weak"

[severity.findings]
weakly_exposed = "warning"
static_unknown = "note"

[severity.seams]
weakly_gripped = "warning"
opaque = "info"

# `crate` must name a Cargo package in your workspace; `ripr config validate`
# rejects a name that matches none.
[[overrides]]
crate = "xtask"
severity.findings.weakly_exposed = "note"

[lsp]
seam_diagnostics = true

[reports]
max_related_tests = 5

[suppressions]
path = ".ripr/suppressions.toml"

[languages]
enabled = ["rust"]
```

## Precedence

For CLI options that expose an environment fallback:

```
CLI flag  >  environment fallback  >  ripr.toml  >  command default
```

Apply only the layers an option actually supports: most `ripr.toml` keys have
no environment counterpart, and process-only tuning variables in the table
above do not have a CLI/config equivalent. For example, an explicit
`ripr check --git-timeout` overrides `RIPR_GIT_TIMEOUT`; there is no
`ripr.toml` key for that deadline. Options without an environment fallback
retain `CLI flag > ripr.toml > CheckInput::default()`.

Labels are an additive exception: `impacted-evidence --label`/`--labels`
union with labels read from `GITHUB_PR_LABELS` or its `PR_LABELS` fallback.
An explicitly empty `GITHUB_PR_LABELS` does not fall through to `PR_LABELS`.

For LSP, the negotiated configuration transport decides (see "LSP
configuration pull" above):

```
pull mode:      valid pulled setting  >  LSP initializationOptions  >  ripr.toml  >  CheckInput::default()
other modes:    LSP initializationOptions  >  ripr.toml  >  CheckInput::default()
```

## See also

- [Static exposure model](STATIC_EXPOSURE_MODEL.md) — what each mode and
  exposure class actually means.
- [Output schema](OUTPUT_SCHEMA.md) — the stable JSON contracts for `--json`,
  badges, SARIF, and the `context` command.
- [Editor extension](EDITOR_EXTENSION.md) and
  [Server provisioning](SERVER_PROVISIONING.md) — how VS Code launches and
  resolves the server.
- [Language adapter preview workflow](LANGUAGE_ADAPTER_PREVIEW.md) — how to
  enable and interpret TypeScript/JavaScript and Python (both marker-auto
  unless `ripr.toml` sets an `enabled` list; opt out with `enabled = ["rust"]`) evidence.
- [Roadmap](ROADMAP.md) and
  [Implementation plan](IMPLEMENTATION_PLAN.md) — product direction and
  current implementation work.
